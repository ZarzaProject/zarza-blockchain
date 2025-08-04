use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use zarza_core::{Result, ZarzaError, hash_sha3_256};
use rand::{Rng, SeedableRng};
use rand::rngs::StdRng;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidatorInfo {
    pub public_key: [u8; 32],
    pub stake: u64,
    pub is_active: bool,
    pub last_block_height: u64,
    pub is_slashed: bool,
}

#[derive(Debug)]
pub struct ValidatorSet {
    pub validators: HashMap<[u8; 32], ValidatorInfo>,
    pub active_validators: Vec<[u8; 32]>,
    pub total_stake: u64,
}

impl ValidatorSet {
    pub fn new() -> Self {
        Self {
            validators: HashMap::new(),
            active_validators: Vec::new(),
            total_stake: 0,
        }
    }
    
    pub fn add_validator(&mut self, validator: ValidatorInfo) {
        let public_key = validator.public_key;
        let stake = validator.stake;
        
        if validator.is_active && !validator.is_slashed {
            self.active_validators.push(public_key);
            self.total_stake += stake;
        }
        
        self.validators.insert(public_key, validator);
    }
    
    pub fn remove_validator(&mut self, public_key: &[u8; 32]) {
        if let Some(validator) = self.validators.remove(public_key) {
            if validator.is_active {
                self.active_validators.retain(|&pk| pk != *public_key);
                self.total_stake = self.total_stake.saturating_sub(validator.stake);
            }
        }
    }
    
    pub fn get_validator(&self, public_key: &[u8; 32]) -> Option<&ValidatorInfo> {
        self.validators.get(public_key)
    }
    
    pub fn get_validator_mut(&mut self, public_key: &[u8; 32]) -> Option<&mut ValidatorInfo> {
        self.validators.get_mut(public_key)
    }
    
    pub fn update_validator_stake(&mut self, public_key: &[u8; 32], new_stake: u64) -> Result<()> {
        if let Some(validator) = self.validators.get_mut(public_key) {
            let old_stake = validator.stake;
            validator.stake = new_stake;
            
            if validator.is_active {
                self.total_stake = self.total_stake.saturating_sub(old_stake) + new_stake;
            }
            
            Ok(())
        } else {
            Err(ZarzaError::ConsensusError("Validator not found".to_string()))
        }
    }
    
    pub fn activate_validator(&mut self, public_key: &[u8; 32]) -> Result<()> {
        if let Some(validator) = self.validators.get_mut(public_key) {
            if !validator.is_active && !validator.is_slashed {
                validator.is_active = true;
                self.active_validators.push(*public_key);
                self.total_stake += validator.stake;
            }
            Ok(())
        } else {
            Err(ZarzaError::ConsensusError("Validator not found".to_string()))
        }
    }
    
    pub fn deactivate_validator(&mut self, public_key: &[u8; 32]) -> Result<()> {
        if let Some(validator) = self.validators.get_mut(public_key) {
            if validator.is_active {
                validator.is_active = false;
                self.active_validators.retain(|&pk| pk != *public_key);
                self.total_stake = self.total_stake.saturating_sub(validator.stake);
            }
            Ok(())
        } else {
            Err(ZarzaError::ConsensusError("Validator not found".to_string()))
        }
    }
    
    pub fn select_validator_for_slot(&self, block_height: u64, previous_hash: &[u8; 32]) -> Option<ValidatorInfo> {
        if self.active_validators.is_empty() {
            return None;
        }
        
        // Create deterministic seed from block height and previous hash
        let mut seed_data = Vec::new();
        seed_data.extend_from_slice(&block_height.to_be_bytes());
        seed_data.extend_from_slice(previous_hash);
        let seed_hash = hash_sha3_256(&seed_data);
        
        // Use first 8 bytes as seed for RNG
        let seed = u64::from_be_bytes([
            seed_hash[0], seed_hash[1], seed_hash[2], seed_hash[3],
            seed_hash[4], seed_hash[5], seed_hash[6], seed_hash[7],
        ]);
        
        let mut rng = StdRng::seed_from_u64(seed);
        
        // Weighted selection based on stake
        let random_stake = rng.gen_range(0..self.total_stake);
        let mut cumulative_stake = 0;
        
        for &public_key in &self.active_validators {
            if let Some(validator) = self.validators.get(&public_key) {
                cumulative_stake += validator.stake;
                if random_stake < cumulative_stake {
                    return Some(validator.clone());
                }
            }
        }
        
        // Fallback to first validator if something goes wrong
        self.active_validators
            .first()
            .and_then(|pk| self.validators.get(pk))
            .cloned()
    }
    
    pub fn update_validator_activity(&mut self, public_key: &[u8; 32], block_height: u64) {
        if let Some(validator) = self.validators.get_mut(public_key) {
            validator.last_block_height = block_height;
        }
    }
    
    pub fn get_inactive_validators(&self, current_height: u64, max_inactive_blocks: u64) -> Vec<[u8; 32]> {
        self.validators
            .iter()
            .filter(|(_, validator)| {
                validator.is_active && 
                current_height.saturating_sub(validator.last_block_height) > max_inactive_blocks
            })
            .map(|(&pk, _)| pk)
            .collect()
    }
    
    pub fn update_for_new_epoch(&mut self, block_height: u64, config: &super::ConsensusConfig) -> Result<()> {
        // Remove slashed validators
        let slashed_validators: Vec<_> = self.validators
            .iter()
            .filter(|(_, v)| v.is_slashed)
            .map(|(&pk, _)| pk)
            .collect();
        
        for pk in slashed_validators {
            self.remove_validator(&pk);
        }
        
        // Deactivate validators with insufficient stake
        let insufficient_stake_validators: Vec<_> = self.validators
            .iter()
            .filter(|(_, v)| v.stake < config.min_stake_amount)
            .map(|(&pk, _)| pk)
            .collect();
        
        for pk in insufficient_stake_validators {
            self.deactivate_validator(&pk)?;
        }
        
        // Limit number of active validators
        if self.active_validators.len() > config.max_validators {
            // Sort by stake (descending) and keep only top validators
            let mut validator_stakes: Vec<_> = self.active_validators
                .iter()
                .filter_map(|&pk| {
                    self.validators.get(&pk).map(|v| (pk, v.stake))
                })
                .collect();
            
            validator_stakes.sort_by(|a, b| b.1.cmp(&a.1));
            
            // Deactivate validators beyond the limit
            for &(pk, _) in &validator_stakes[config.max_validators..] {
                self.deactivate_validator(&pk)?;
            }
        }
        
        tracing::info!(
            "Updated validator set for epoch at height {}: {} active validators, total stake: {}",
            block_height,
            self.active_validators.len(),
            self.total_stake
        );
        
        Ok(())
    }
    
    pub fn get_validator_count(&self) -> usize {
        self.validators.len()
    }
    
    pub fn get_active_validator_count(&self) -> usize {
        self.active_validators.len()
    }
    
    pub fn get_total_stake(&self) -> u64 {
        self.total_stake
    }
    
    pub fn get_validator_stake_percentage(&self, public_key: &[u8; 32]) -> f64 {
        if let Some(validator) = self.validators.get(public_key) {
            if self.total_stake > 0 {
                (validator.stake as f64 / self.total_stake as f64) * 100.0
            } else {
                0.0
            }
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone)]
pub struct ValidatorRewards {
    pub validator_rewards: HashMap<[u8; 32], u64>,
    pub delegator_rewards: HashMap<String, u64>,
}

impl ValidatorRewards {
    pub fn new() -> Self {
        Self {
            validator_rewards: HashMap::new(),
            delegator_rewards: HashMap::new(),
        }
    }
    
    pub fn add_validator_reward(&mut self, public_key: [u8; 32], amount: u64) {
        *self.validator_rewards.entry(public_key).or_insert(0) += amount;
    }
    
    pub fn add_delegator_reward(&mut self, address: String, amount: u64) {
        *self.delegator_rewards.entry(address).or_insert(0) += amount;
    }
    
    pub fn get_validator_reward(&self, public_key: &[u8; 32]) -> u64 {
        self.validator_rewards.get(public_key).copied().unwrap_or(0)
    }
    
    pub fn get_delegator_reward(&self, address: &str) -> u64 {
        self.delegator_rewards.get(address).copied().unwrap_or(0)
    }
    
    pub fn clear(&mut self) {
        self.validator_rewards.clear();
        self.delegator_rewards.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zarza_core::ZarzaKeypair;
    
    #[test]
    fn test_validator_set() {
        let mut validator_set = ValidatorSet::new();
        
        let keypair = ZarzaKeypair::generate();
        let validator = ValidatorInfo {
            public_key: keypair.public_key(),
            stake: 1000,
            is_active: true,
            last_block_height: 0,
            is_slashed: false,
        };
        
        validator_set.add_validator(validator.clone());
        
        assert_eq!(validator_set.get_validator_count(), 1);
        assert_eq!(validator_set.get_active_validator_count(), 1);
        assert_eq!(validator_set.get_total_stake(), 1000);
        
        let retrieved = validator_set.get_validator(&keypair.public_key()).unwrap();
        assert_eq!(retrieved.stake, 1000);
        assert!(retrieved.is_active);
    }
    
    #[test]
    fn test_validator_selection() {
        let mut validator_set = ValidatorSet::new();
        
        // Add multiple validators with different stakes
        for i in 0..3 {
            let keypair = ZarzaKeypair::generate();
            let validator = ValidatorInfo {
                public_key: keypair.public_key(),
                stake: (i + 1) * 1000,
                is_active: true,
                last_block_height: 0,
                is_slashed: false,
            };
            validator_set.add_validator(validator);
        }
        
        let previous_hash = [1u8; 32];
        let selected = validator_set.select_validator_for_slot(100, &previous_hash);
        
        assert!(selected.is_some());
        assert!(selected.unwrap().is_active);
    }
}