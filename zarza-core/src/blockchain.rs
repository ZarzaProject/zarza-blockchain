use std::collections::HashMap;
use tokio::sync::RwLock;
use crate::block::Block;
use crate::transaction::{Transaction, UTXO};
use crate::storage::Storage;
use crate::error::{Result, ZarzaError};
use crate::config::ConsensusConfig;
use zrzhash::ZrzHash;

pub struct Blockchain {
    storage: Storage,
    utxo_set: RwLock<HashMap<String, UTXO>>, // tx_id:output_index -> UTXO
    consensus_config: ConsensusConfig,
    current_difficulty: RwLock<u64>,
}

impl Blockchain {
    pub async fn new(storage: Storage, consensus_config: ConsensusConfig) -> Result<Self> {
        let blockchain = Self {
            storage,
            utxo_set: RwLock::new(HashMap::new()),
            current_difficulty: RwLock::new(consensus_config.initial_difficulty),
            consensus_config,
        };

        // Initialize with genesis block if blockchain is empty
        if blockchain.get_height().await? == 0 {
            let genesis = Block::genesis_block();
            blockchain.add_block(genesis).await?;
        }

        // Load UTXO set
        blockchain.rebuild_utxo_set().await?;

        Ok(blockchain)
    }

    pub async fn add_block(&self, mut block: Block) -> Result<()> {
        // Validate block
        self.validate_block(&block).await?;

        // Update difficulty if needed
        if block.header.height % self.consensus_config.difficulty_adjustment_interval == 0 && block.header.height > 0 {
            let new_difficulty = self.calculate_new_difficulty(block.header.height).await?;
            *self.current_difficulty.write().await = new_difficulty;
            block.header.difficulty = new_difficulty;
        }

        // Store block
        self.storage.store_block(&block).await?;

        // Update UTXO set
        self.update_utxo_set(&block).await?;

        Ok(())
    }

    pub async fn validate_block(&self, block: &Block) -> Result<()> {
        // Basic block validation
        block.validate()?;

        // Check if previous block exists (except for genesis)
        if block.header.height > 0 {
            let prev_block = self.storage.get_block(&block.header.previous_hash).await?;
            if prev_block.header.height + 1 != block.header.height {
                return Err(ZarzaError::InvalidBlock("Invalid block height".to_string()));
            }
        }

        // Validate transactions against UTXO set
        self.validate_block_transactions(block).await?;

        // Check block reward
        self.validate_block_reward(block).await?;

        Ok(())
    }

    async fn validate_block_transactions(&self, block: &Block) -> Result<()> {
        let utxo_set = self.utxo_set.read().await;
        let mut temp_utxos = utxo_set.clone();

        for (i, tx) in block.transactions.iter().enumerate() {
            if i == 0 {
                // Skip coinbase transaction
                continue;
            }

            // Check inputs exist and are unspent
            let mut input_value = 0u64;
            for input in &tx.inputs {
                let utxo_key = format!("{}:{}", input.previous_tx_id, input.output_index);
                let utxo = temp_utxos.get(&utxo_key)
                    .ok_or(ZarzaError::InvalidTransaction("UTXO not found".to_string()))?;

                if utxo.is_spent {
                    return Err(ZarzaError::InvalidTransaction("UTXO already spent".to_string()));
                }

                input_value += utxo.amount;
                temp_utxos.remove(&utxo_key);
            }

            // Check output value doesn't exceed input value
            let output_value = tx.get_output_value();
            if output_value + tx.fee > input_value {
                return Err(ZarzaError::InvalidTransaction("Output exceeds input".to_string()));
            }

            // Add new UTXOs
            for (index, output) in tx.outputs.iter().enumerate() {
                let utxo_key = format!("{}:{}", tx.id, index);
                temp_utxos.insert(utxo_key, UTXO::new(
                    tx.id.clone(),
                    index as u32,
                    output.address.clone(),
                    output.amount,
                ));
            }
        }

        Ok(())
    }

    async fn validate_block_reward(&self, block: &Block) -> Result<()> {
        let coinbase_tx = &block.transactions[0];
        let expected_reward = self.calculate_block_reward(block.header.height);
        let transaction_fees = block.get_transaction_fees();
        let total_reward = expected_reward + transaction_fees;

        let coinbase_output_value = coinbase_tx.get_output_value();
        if coinbase_output_value != total_reward {
            return Err(ZarzaError::InvalidBlock("Invalid block reward".to_string()));
        }

        Ok(())
    }

    fn calculate_block_reward(&self, height: u64) -> u64 {
        let halvings = height / self.consensus_config.halving_interval;
        if halvings >= 64 {
            return 0; // No more rewards after 64 halvings
        }
        
        self.consensus_config.block_reward >> halvings
    }

    async fn calculate_new_difficulty(&self, height: u64) -> Result<u64> {
        if height < self.consensus_config.difficulty_adjustment_interval {
            return Ok(*self.current_difficulty.read().await);
        }

        let start_height = height - self.consensus_config.difficulty_adjustment_interval;
        let start_block = self.get_block_by_height(start_height).await?;
        let end_block = self.get_block_by_height(height - 1).await?;

        let actual_time = (end_block.header.timestamp - start_block.header.timestamp).num_seconds() as u64;
        let target_time = self.consensus_config.difficulty_adjustment_interval * 60; // 1 minute per block

        let current_difficulty = *self.current_difficulty.read().await;
        
        if actual_time == 0 {
            return Ok(current_difficulty);
        }

        let new_difficulty = if actual_time > target_time * 2 {
            // Too slow, decrease difficulty
            current_difficulty * target_time / actual_time
        } else if actual_time < target_time / 2 {
            // Too fast, increase difficulty
            current_difficulty * target_time / actual_time
        } else {
            current_difficulty
        };

        // Limit difficulty changes to 4x in either direction
        let max_difficulty = current_difficulty * 4;
        let min_difficulty = current_difficulty / 4;

        Ok(new_difficulty.clamp(min_difficulty, max_difficulty))
    }

    async fn update_utxo_set(&self, block: &Block) -> Result<()> {
        let mut utxo_set = self.utxo_set.write().await;

        for tx in &block.transactions {
            // Remove spent UTXOs
            for input in &tx.inputs {
                let utxo_key = format!("{}:{}", input.previous_tx_id, input.output_index);
                if let Some(mut utxo) = utxo_set.remove(&utxo_key) {
                    utxo.spend();
                    // Store spent UTXO for audit trail
                    self.storage.store_spent_utxo(&utxo).await?;
                }
            }

            // Add new UTXOs
            for (index, output) in tx.outputs.iter().enumerate() {
                let utxo_key = format!("{}:{}", tx.id, index);
                let utxo = UTXO::new(
                    tx.id.clone(),
                    index as u32,
                    output.address.clone(),
                    output.amount,
                );
                utxo_set.insert(utxo_key, utxo);
            }
        }

        Ok(())
    }

    async fn rebuild_utxo_set(&self) -> Result<()> {
        let mut utxo_set = HashMap::new();
        let height = self.get_height().await?;

        for h in 0..=height {
            let block = self.get_block_by_height(h).await?;
            
            for tx in &block.transactions {
                // Remove spent UTXOs
                for input in &tx.inputs {
                    let utxo_key = format!("{}:{}", input.previous_tx_id, input.output_index);
                    utxo_set.remove(&utxo_key);
                }

                // Add new UTXOs
                for (index, output) in tx.outputs.iter().enumerate() {
                    let utxo_key = format!("{}:{}", tx.id, index);
                    let utxo = UTXO::new(
                        tx.id.clone(),
                        index as u32,
                        output.address.clone(),
                        output.amount,
                    );
                    utxo_set.insert(utxo_key, utxo);
                }
            }
        }

        *self.utxo_set.write().await = utxo_set;
        Ok(())
    }

    pub async fn get_balance(&self, address: &str) -> Result<u64> {
        let utxo_set = self.utxo_set.read().await;
        let balance = utxo_set
            .values()
            .filter(|utxo| utxo.address == address && !utxo.is_spent)
            .map(|utxo| utxo.amount)
            .sum();
        
        Ok(balance)
    }

    pub async fn get_utxos_for_address(&self, address: &str) -> Result<Vec<UTXO>> {
        let utxo_set = self.utxo_set.read().await;
        let utxos = utxo_set
            .values()
            .filter(|utxo| utxo.address == address && !utxo.is_spent)
            .cloned()
            .collect();
        
        Ok(utxos)
    }

    pub async fn get_height(&self) -> Result<u64> {
        self.storage.get_blockchain_height().await
    }

    pub async fn get_best_block(&self) -> Result<Block> {
        let height = self.get_height().await?;
        self.get_block_by_height(height).await
    }

    pub async fn get_block_by_height(&self, height: u64) -> Result<Block> {
        self.storage.get_block_by_height(height).await
    }

    pub async fn get_block_by_hash(&self, hash: &str) -> Result<Block> {
        self.storage.get_block(hash).await
    }

    pub async fn get_transaction(&self, tx_id: &str) -> Result<Transaction> {
        self.storage.get_transaction(tx_id).await
    }

    pub async fn has_transaction(&self, tx_id: &str) -> Result<bool> {
        self.storage.has_transaction(tx_id).await
    }

    pub async fn get_current_difficulty(&self) -> u64 {
        *self.current_difficulty.read().await
    }

    pub async fn get_total_supply(&self) -> Result<u64> {
        let height = self.get_height().await?;
        let mut total_supply = 0u64;

        for h in 0..=height {
            let reward = self.calculate_block_reward(h);
            total_supply += reward;
        }

        Ok(total_supply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use tempfile::TempDir;

    #[tokio::test]
    async fn test_blockchain_creation() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();
        
        let blockchain = Blockchain::new(storage, config.consensus).await.unwrap();
        
        assert_eq!(blockchain.get_height().await.unwrap(), 0);
        
        let genesis = blockchain.get_best_block().await.unwrap();
        assert_eq!(genesis.header.height, 0);
        assert!(genesis.transactions[0].is_coinbase());
    }

    #[tokio::test]
    async fn test_block_reward_calculation() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();
        
        let blockchain = Blockchain::new(storage, config.consensus.clone()).await.unwrap();
        
        // Test initial reward
        assert_eq!(blockchain.calculate_block_reward(0), config.consensus.block_reward);
        
        // Test first halving
        let halving_height = config.consensus.halving_interval;
        assert_eq!(blockchain.calculate_block_reward(halving_height), config.consensus.block_reward / 2);
    }
}