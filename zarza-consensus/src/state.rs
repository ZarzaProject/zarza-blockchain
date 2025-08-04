use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use zarza_core::{Result, ZarzaError};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsensusState {
    pub current_epoch: u64,
    pub epoch_start_height: u64,
    pub last_finalized_height: u64,
    pub pending_slashes: HashMap<[u8; 32], SlashInfo>,
    pub validator_performance: HashMap<[u8; 32], ValidatorPerformance>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlashInfo {
    pub reason: String,
    pub amount: u64,
    pub block_height: u64,
    pub evidence_hash: [u8; 32],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidatorPerformance {
    pub blocks_produced: u64,
    pub blocks_missed: u64,
    pub last_active_epoch: u64,
    pub uptime_percentage: f64,
}

impl ConsensusState {
    pub fn new() -> Self {
        Self {
            current_epoch: 0,
            epoch_start_height: 0,
            last_finalized_height: 0,
            pending_slashes: HashMap::new(),
            validator_performance: HashMap::new(),
        }
    }
    
    pub fn start_new_epoch(&mut self, block_height: u64) {
        self.current_epoch += 1;
        self.epoch_start_height = block_height;
        
        // Reset performance metrics for new epoch
        for performance in self.validator_performance.values_mut() {
            performance.blocks_produced = 0;
            performance.blocks_missed = 0;
        }
        
        tracing::info!("Started epoch {} at block height {}", self.current_epoch, block_height);
    }
    
    pub fn record_block_production(&mut self, validator_key: &[u8; 32]) {
        let performance = self.validator_performance
            .entry(*validator_key)
            .or_insert_with(|| ValidatorPerformance {
                blocks_produced: 0,
                blocks_missed: 0,
                last_active_epoch: self.current_epoch,
                uptime_percentage: 100.0,
            });
        
        performance.blocks_produced += 1;
        performance.last_active_epoch = self.current_epoch;
        self.update_uptime_percentage(validator_key);
    }
    
    pub fn record_missed_block(&mut self, validator_key: &[u8; 32]) {
        let performance = self.validator_performance
            .entry(*validator_key)
            .or_insert_with(|| ValidatorPerformance {
                blocks_produced: 0,
                blocks_missed: 0,
                last_active_epoch: self.current_epoch,
                uptime_percentage: 100.0,
            });
        
        performance.blocks_missed += 1;
        self.update_uptime_percentage(validator_key);
    }
    
    fn update_uptime_percentage(&mut self, validator_key: &[u8; 32]) {
        if let Some(performance) = self.validator_performance.get_mut(validator_key) {
            let total_slots = performance.blocks_produced + performance.blocks_missed;
            if total_slots > 0 {
                performance.uptime_percentage = 
                    (performance.blocks_produced as f64 / total_slots as f64) * 100.0;
            }
        }
    }
    
    pub fn add_pending_slash(&mut self, validator_key: [u8; 32], slash_info: SlashInfo) {
        self.pending_slashes.insert(validator_key, slash_info);
    }
    
    pub fn remove_pending_slash(&mut self, validator_key: &[u8; 32]) -> Option<SlashInfo> {
        self.pending_slashes.remove(validator_key)
    }
    
    pub fn get_validator_performance(&self, validator_key: &[u8; 32]) -> Option<&ValidatorPerformance> {
        self.validator_performance.get(validator_key)
    }
    
    pub fn finalize_block(&mut self, block_height: u64) {
        self.last_finalized_height = block_height;
    }
    
    pub fn is_block_finalized(&self, block_height: u64) -> bool {
        block_height <= self.last_finalized_height
    }
    
    pub fn get_epoch_progress(&self, current_height: u64, epoch_length: u64) -> f64 {
        let blocks_in_epoch = current_height.saturating_sub(self.epoch_start_height);
        (blocks_in_epoch as f64 / epoch_length as f64) * 100.0
    }
    
    pub fn get_low_performance_validators(&self, min_uptime: f64) -> Vec<[u8; 32]> {
        self.validator_performance
            .iter()
            .filter(|(_, performance)| {
                performance.last_active_epoch == self.current_epoch &&
                performance.uptime_percentage < min_uptime
            })
            .map(|(&key, _)| key)
            .collect()
    }
    
    pub fn cleanup_old_performance_data(&mut self, epochs_to_keep: u64) {
        let cutoff_epoch = self.current_epoch.saturating_sub(epochs_to_keep);
        
        self.validator_performance.retain(|_, performance| {
            performance.last_active_epoch > cutoff_epoch
        });
    }
}

impl Default for ConsensusState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zarza_core::ZarzaKeypair;
    
    #[test]
    fn test_consensus_state() {
        let mut state = ConsensusState::new();
        
        assert_eq!(state.current_epoch, 0);
        assert_eq!(state.last_finalized_height, 0);
        
        state.start_new_epoch(1000);
        assert_eq!(state.current_epoch, 1);
        assert_eq!(state.epoch_start_height, 1000);
    }
    
    #[test]
    fn test_validator_performance() {
        let mut state = ConsensusState::new();
        let keypair = ZarzaKeypair::generate();
        let validator_key = keypair.public_key();
        
        // Record some block productions
        state.record_block_production(&validator_key);
        state.record_block_production(&validator_key);
        state.record_missed_block(&validator_key);
        
        let performance = state.get_validator_performance(&validator_key).unwrap();
        assert_eq!(performance.blocks_produced, 2);
        assert_eq!(performance.blocks_missed, 1);
        assert!((performance.uptime_percentage - 66.67).abs() < 0.1);
    }
    
    #[test]
    fn test_block_finalization() {
        let mut state = ConsensusState::new();
        
        assert!(!state.is_block_finalized(100));
        
        state.finalize_block(100);
        assert!(state.is_block_finalized(100));
        assert!(state.is_block_finalized(50));
        assert!(!state.is_block_finalized(101));
    }
}