use std::sync::Arc;
use tokio::sync::RwLock;
use tracing::{info, warn, error};

use zarza_core::{Block, Transaction, Blockchain, Config};
use zarza_core::error::{Result, ZarzaError};
use crate::difficulty::DifficultyAdjuster;
use crate::validator::BlockValidator;

pub struct ConsensusEngine {
    blockchain: Arc<Blockchain>,
    difficulty_adjuster: DifficultyAdjuster,
    block_validator: BlockValidator,
    config: zarza_core::config::ConsensusConfig,
    current_difficulty: Arc<RwLock<u64>>,
}

impl ConsensusEngine {
    pub fn new(
        blockchain: Arc<Blockchain>,
        config: zarza_core::config::ConsensusConfig,
    ) -> Self {
        let difficulty_adjuster = DifficultyAdjuster::new(
            config.difficulty_adjustment_interval,
            60, // target block time in seconds
        );
        
        let block_validator = BlockValidator::new(config.clone());
        let current_difficulty = Arc::new(RwLock::new(config.initial_difficulty));

        Self {
            blockchain,
            difficulty_adjuster,
            block_validator,
            config,
            current_difficulty,
        }
    }

    pub async fn validate_and_add_block(&self, block: Block) -> Result<()> {
        info!("Validating block at height {}", block.header.height);

        // Validate block structure and content
        self.block_validator.validate_block(&block).await?;

        // Validate against blockchain state
        self.validate_block_against_chain(&block).await?;

        // Check if difficulty adjustment is needed
        if block.header.height % self.config.difficulty_adjustment_interval == 0 && block.header.height > 0 {
            let new_difficulty = self.calculate_difficulty_adjustment(block.header.height).await?;
            *self.current_difficulty.write().await = new_difficulty;
            info!("Difficulty adjusted to: {}", new_difficulty);
        }

        // Add block to blockchain
        self.blockchain.add_block(block.clone()).await?;

        info!("Block {} added to blockchain at height {}", block.header.hash, block.header.height);
        Ok(())
    }

    async fn validate_block_against_chain(&self, block: &Block) -> Result<()> {
        // Check if previous block exists
        if block.header.height > 0 {
            let prev_block = self.blockchain.get_block_by_hash(&block.header.previous_hash).await
                .map_err(|_| ZarzaError::ConsensusError("Previous block not found".to_string()))?;

            // Verify height sequence
            if prev_block.header.height + 1 != block.header.height {
                return Err(ZarzaError::ConsensusError("Invalid block height sequence".to_string()));
            }

            // Verify timestamp is after previous block
            if block.header.timestamp <= prev_block.header.timestamp {
                return Err(ZarzaError::ConsensusError("Block timestamp not after previous block".to_string()));
            }
        }

        // Validate transactions against current UTXO set
        for (i, tx) in block.transactions.iter().enumerate() {
            if i == 0 {
                // Validate coinbase transaction
                self.validate_coinbase_transaction(tx, block.header.height).await?;
            } else {
                // Validate regular transaction
                self.validate_transaction_against_utxos(tx).await?;
            }
        }

        Ok(())
    }

    async fn validate_coinbase_transaction(&self, tx: &Transaction, height: u64) -> Result<()> {
        if !tx.is_coinbase() {
            return Err(ZarzaError::ConsensusError("First transaction is not coinbase".to_string()));
        }

        // Calculate expected block reward
        let expected_reward = self.calculate_block_reward(height);
        let actual_reward = tx.get_output_value();

        if actual_reward > expected_reward {
            return Err(ZarzaError::ConsensusError("Coinbase reward exceeds maximum".to_string()));
        }

        Ok(())
    }

    async fn validate_transaction_against_utxos(&self, tx: &Transaction) -> Result<()> {
        let mut input_value = 0u64;

        // Check all inputs exist and are unspent
        for input in &tx.inputs {
            // In a real implementation, you would check the UTXO set
            // For now, we'll assume the blockchain handles this validation
            input_value += 100; // Placeholder
        }

        let output_value = tx.get_output_value();
        if output_value + tx.fee > input_value {
            return Err(ZarzaError::ConsensusError("Transaction output exceeds input".to_string()));
        }

        Ok(())
    }

    fn calculate_block_reward(&self, height: u64) -> u64 {
        let halvings = height / self.config.halving_interval;
        if halvings >= 64 {
            return 0;
        }
        self.config.block_reward >> halvings
    }

    async fn calculate_difficulty_adjustment(&self, height: u64) -> Result<u64> {
        if height < self.config.difficulty_adjustment_interval {
            return Ok(*self.current_difficulty.read().await);
        }

        let start_height = height - self.config.difficulty_adjustment_interval;
        let start_block = self.blockchain.get_block_by_height(start_height).await?;
        let end_block = self.blockchain.get_block_by_height(height - 1).await?;

        let actual_time = (end_block.header.timestamp - start_block.header.timestamp).num_seconds() as u64;
        let current_difficulty = *self.current_difficulty.read().await;

        let new_difficulty = self.difficulty_adjuster.calculate_new_difficulty(
            current_difficulty,
            actual_time,
        );

        Ok(new_difficulty)
    }

    pub async fn get_current_difficulty(&self) -> u64 {
        *self.current_difficulty.read().await
    }

    pub async fn validate_transaction(&self, tx: &Transaction) -> Result<()> {
        // Basic transaction validation
        tx.validate()?;

        // Check against mempool and blockchain
        if self.blockchain.has_transaction(&tx.id).await? {
            return Err(ZarzaError::ConsensusError("Transaction already exists".to_string()));
        }

        // Validate against current UTXO set
        self.validate_transaction_against_utxos(tx).await?;

        Ok(())
    }

    pub async fn is_valid_chain(&self) -> Result<bool> {
        let height = self.blockchain.get_height().await?;
        
        for h in 0..=height {
            let block = self.blockchain.get_block_by_height(h).await?;
            
            if let Err(e) = self.block_validator.validate_block(&block).await {
                warn!("Invalid block at height {}: {}", h, e);
                return Ok(false);
            }
        }

        Ok(true)
    }

    pub async fn get_chain_work(&self) -> Result<u64> {
        let height = self.blockchain.get_height().await?;
        let mut total_work = 0u64;

        for h in 0..=height {
            let block = self.blockchain.get_block_by_height(h).await?;
            // Simplified work calculation
            total_work += block.header.difficulty;
        }

        Ok(total_work)
    }

    pub fn get_config(&self) -> &zarza_core::config::ConsensusConfig {
        &self.config
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zarza_core::{Config, Storage};
    use tempfile::TempDir;

    #[tokio::test]
    async fn test_consensus_engine_creation() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();
        let blockchain = Arc::new(Blockchain::new(storage, config.consensus.clone()).await.unwrap());
        
        let consensus = ConsensusEngine::new(blockchain, config.consensus);
        
        assert_eq!(consensus.get_current_difficulty().await, config.consensus.initial_difficulty);
    }

    #[tokio::test]
    async fn test_block_reward_calculation() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();
        let blockchain = Arc::new(Blockchain::new(storage, config.consensus.clone()).await.unwrap());
        
        let consensus = ConsensusEngine::new(blockchain, config.consensus.clone());
        
        // Test initial reward
        assert_eq!(consensus.calculate_block_reward(0), config.consensus.block_reward);
        
        // Test first halving
        let halving_height = config.consensus.halving_interval;
        assert_eq!(consensus.calculate_block_reward(halving_height), config.consensus.block_reward / 2);
    }
}