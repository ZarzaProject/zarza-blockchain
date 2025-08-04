use zarza_core::{hash_sha3_256, calculate_stake_weight, meets_stake_target};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use rand::{Rng, SeedableRng};
use rand::rngs::StdRng;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StakeInfo {
    pub amount: u64,
    pub timestamp: u64,
    pub address: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProofOfStake {
    pub stake_modifier: [u8; 32],
    pub target_difficulty: u64,
    pub min_coin_age: u64, // Minimum age in seconds for coins to be eligible
    pub max_coin_age: u64, // Maximum age for coin age calculation
}

impl Default for ProofOfStake {
    fn default() -> Self {
        Self {
            stake_modifier: [0u8; 32],
            target_difficulty: 1000000,
            min_coin_age: 86400,    // 1 day
            max_coin_age: 2592000,  // 30 days
        }
    }
}

impl ProofOfStake {
    pub fn new(initial_difficulty: u64) -> Self {
        Self {
            target_difficulty: initial_difficulty,
            ..Default::default()
        }
    }
    
    pub fn calculate_stake_modifier(&mut self, previous_modifier: &[u8; 32], block_hash: &[u8; 32]) {
        let mut combined = Vec::new();
        combined.extend_from_slice(previous_modifier);
        combined.extend_from_slice(block_hash);
        self.stake_modifier = hash_sha3_256(&combined);
    }
    
    pub fn check_stake_kernel(
        &self,
        stake_info: &StakeInfo,
        current_time: u64,
        previous_block_hash: &[u8; 32],
    ) -> bool {
        // Calculate coin age
        let coin_age = current_time.saturating_sub(stake_info.timestamp);
        
        // Check minimum coin age
        if coin_age < self.min_coin_age {
            return false;
        }
        
        // Cap coin age for calculation
        let effective_coin_age = coin_age.min(self.max_coin_age);
        
        // Calculate stake weight
        let stake_weight = calculate_stake_weight(stake_info.amount, effective_coin_age);
        
        // Create kernel hash input
        let mut kernel_input = Vec::new();
        kernel_input.extend_from_slice(&self.stake_modifier);
        kernel_input.extend_from_slice(previous_block_hash);
        kernel_input.extend_from_slice(stake_info.address.as_bytes());
        kernel_input.extend_from_slice(&stake_info.timestamp.to_be_bytes());
        kernel_input.extend_from_slice(&current_time.to_be_bytes());
        
        let kernel_hash = hash_sha3_256(&kernel_input);
        
        // Check if kernel meets stake target
        meets_stake_target(stake_weight, self.target_difficulty, &kernel_hash)
    }
    
    pub fn find_valid_stake_kernel(
        &self,
        stakes: &[StakeInfo],
        current_time: u64,
        previous_block_hash: &[u8; 32],
        max_iterations: u32,
    ) -> Option<(StakeInfo, u64)> {
        for stake in stakes {
            for i in 0..max_iterations {
                let test_time = current_time + i as u64;
                
                if self.check_stake_kernel(stake, test_time, previous_block_hash) {
                    return Some((stake.clone(), test_time));
                }
            }
        }
        
        None
    }
    
    pub fn adjust_difficulty(&mut self, actual_time: u64, target_time: u64) {
        let adjustment_factor = if actual_time > target_time {
            // Blocks too slow, decrease difficulty
            (actual_time as f64 / target_time as f64).min(4.0)
        } else {
            // Blocks too fast, increase difficulty
            (target_time as f64 / actual_time as f64).min(4.0)
        };
        
        self.target_difficulty = ((self.target_difficulty as f64) / adjustment_factor) as u64;
        self.target_difficulty = self.target_difficulty.max(1000).min(u64::MAX / 1000);
    }
    
    pub fn calculate_network_weight(&self, all_stakes: &[StakeInfo], current_time: u64) -> u64 {
        all_stakes
            .iter()
            .map(|stake| {
                let coin_age = current_time.saturating_sub(stake.timestamp);
                if coin_age >= self.min_coin_age {
                    let effective_coin_age = coin_age.min(self.max_coin_age);
                    calculate_stake_weight(stake.amount, effective_coin_age)
                } else {
                    0
                }
            })
            .sum()
    }
}

#[derive(Debug)]
pub struct StakePool {
    stakes: HashMap<String, Vec<StakeInfo>>,
    total_staked: u64,
}

impl StakePool {
    pub fn new() -> Self {
        Self {
            stakes: HashMap::new(),
            total_staked: 0,
        }
    }
    
    pub fn add_stake(&mut self, address: String, amount: u64, timestamp: u64) {
        let stake_info = StakeInfo {
            amount,
            timestamp,
            address: address.clone(),
        };
        
        self.stakes
            .entry(address)
            .or_insert_with(Vec::new)
            .push(stake_info);
        
        self.total_staked += amount;
    }
    
    pub fn remove_stake(&mut self, address: &str, amount: u64) -> bool {
        if let Some(stakes) = self.stakes.get_mut(address) {
            if let Some(pos) = stakes.iter().position(|s| s.amount >= amount) {
                let stake = stakes.remove(pos);
                self.total_staked = self.total_staked.saturating_sub(stake.amount);
                
                if stakes.is_empty() {
                    self.stakes.remove(address);
                }
                
                return true;
            }
        }
        false
    }
    
    pub fn get_stakes_for_address(&self, address: &str) -> Vec<&StakeInfo> {
        self.stakes
            .get(address)
            .map(|stakes| stakes.iter().collect())
            .unwrap_or_default()
    }
    
    pub fn get_all_stakes(&self) -> Vec<&StakeInfo> {
        self.stakes
            .values()
            .flat_map(|stakes| stakes.iter())
            .collect()
    }
    
    pub fn get_total_staked(&self) -> u64 {
        self.total_staked
    }
    
    pub fn get_address_stake(&self, address: &str) -> u64 {
        self.stakes
            .get(address)
            .map(|stakes| stakes.iter().map(|s| s.amount).sum())
            .unwrap_or(0)
    }
}

// Delegated Proof of Stake functionality
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DelegatedStake {
    pub delegator: String,
    pub validator: String,
    pub amount: u64,
    pub timestamp: u64,
}

#[derive(Debug)]
pub struct DelegationPool {
    delegations: HashMap<String, Vec<DelegatedStake>>, // validator -> delegations
    delegator_stakes: HashMap<String, Vec<DelegatedStake>>, // delegator -> stakes
}

impl DelegationPool {
    pub fn new() -> Self {
        Self {
            delegations: HashMap::new(),
            delegator_stakes: HashMap::new(),
        }
    }
    
    pub fn delegate_stake(
        &mut self,
        delegator: String,
        validator: String,
        amount: u64,
        timestamp: u64,
    ) {
        let delegation = DelegatedStake {
            delegator: delegator.clone(),
            validator: validator.clone(),
            amount,
            timestamp,
        };
        
        // Add to validator's delegations
        self.delegations
            .entry(validator)
            .or_insert_with(Vec::new)
            .push(delegation.clone());
        
        // Add to delegator's stakes
        self.delegator_stakes
            .entry(delegator)
            .or_insert_with(Vec::new)
            .push(delegation);
    }
    
    pub fn undelegate_stake(&mut self, delegator: &str, validator: &str, amount: u64) -> bool {
        // Remove from delegator's stakes
        if let Some(stakes) = self.delegator_stakes.get_mut(delegator) {
            if let Some(pos) = stakes.iter().position(|d| d.validator == validator && d.amount >= amount) {
                stakes.remove(pos);
                
                if stakes.is_empty() {
                    self.delegator_stakes.remove(delegator);
                }
            }
        }
        
        // Remove from validator's delegations
        if let Some(delegations) = self.delegations.get_mut(validator) {
            if let Some(pos) = delegations.iter().position(|d| d.delegator == delegator && d.amount >= amount) {
                delegations.remove(pos);
                
                if delegations.is_empty() {
                    self.delegations.remove(validator);
                }
                
                return true;
            }
        }
        
        false
    }
    
    pub fn get_validator_total_stake(&self, validator: &str) -> u64 {
        self.delegations
            .get(validator)
            .map(|delegations| delegations.iter().map(|d| d.amount).sum())
            .unwrap_or(0)
    }
    
    pub fn get_delegator_total_stake(&self, delegator: &str) -> u64 {
        self.delegator_stakes
            .get(delegator)
            .map(|stakes| stakes.iter().map(|d| d.amount).sum())
            .unwrap_or(0)
    }
    
    pub fn get_top_validators(&self, limit: usize) -> Vec<(String, u64)> {
        let mut validators: Vec<_> = self.delegations
            .iter()
            .map(|(validator, delegations)| {
                let total_stake = delegations.iter().map(|d| d.amount).sum();
                (validator.clone(), total_stake)
            })
            .collect();
        
        validators.sort_by(|a, b| b.1.cmp(&a.1));
        validators.into_iter().take(limit).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    
    #[test]
    fn test_stake_pool() {
        let mut pool = StakePool::new();
        
        pool.add_stake("addr1".to_string(), 1000, 12345);
        pool.add_stake("addr2".to_string(), 2000, 12346);
        
        assert_eq!(pool.get_total_staked(), 3000);
        assert_eq!(pool.get_address_stake("addr1"), 1000);
        assert_eq!(pool.get_address_stake("addr2"), 2000);
        
        assert!(pool.remove_stake("addr1", 1000));
        assert_eq!(pool.get_total_staked(), 2000);
        assert_eq!(pool.get_address_stake("addr1"), 0);
    }
    
    #[test]
    fn test_delegation_pool() {
        let mut pool = DelegationPool::new();
        
        pool.delegate_stake("delegator1".to_string(), "validator1".to_string(), 1000, 12345);
        pool.delegate_stake("delegator2".to_string(), "validator1".to_string(), 2000, 12346);
        
        assert_eq!(pool.get_validator_total_stake("validator1"), 3000);
        assert_eq!(pool.get_delegator_total_stake("delegator1"), 1000);
        
        let top_validators = pool.get_top_validators(10);
        assert_eq!(top_validators.len(), 1);
        assert_eq!(top_validators[0].0, "validator1");
        assert_eq!(top_validators[0].1, 3000);
    }
}