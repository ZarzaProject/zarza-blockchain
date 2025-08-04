use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use tokio::sync::mpsc;
use tokio::time::{sleep, Duration};
use tracing::{debug, info, warn};

use zarza_core::{Block, Blockchain, Mempool};
use zarza_core::error::Result;
use zarza_consensus::ConsensusEngine;
use zrzhash::ZrzHash;

pub struct MiningWorker {
    id: usize,
    blockchain: Arc<Blockchain>,
    consensus: Arc<ConsensusEngine>,
    mempool: Arc<Mempool>,
    mining_address: String,
    is_mining: Arc<AtomicBool>,
    block_sender: mpsc::UnboundedSender<Block>,
    stats_sender: mpsc::UnboundedSender<u64>,
}

impl MiningWorker {
    pub fn new(
        id: usize,
        blockchain: Arc<Blockchain>,
        consensus: Arc<ConsensusEngine>,
        mempool: Arc<Mempool>,
        mining_address: String,
        is_mining: Arc<AtomicBool>,
        block_sender: mpsc::UnboundedSender<Block>,
        stats_sender: mpsc::UnboundedSender<u64>,
    ) -> Self {
        Self {
            id,
            blockchain,
            consensus,
            mempool,
            mining_address,
            is_mining,
            block_sender,
            stats_sender,
        }
    }

    pub async fn start(&self) {
        info!("Mining worker {} started", self.id);
        
        while self.is_mining.load(Ordering::Relaxed) {
            match self.mine_block().await {
                Ok(Some(block)) => {
                    info!("Worker {} found block: {}", self.id, block.header.hash);
                    if let Err(e) = self.block_sender.send(block) {
                        warn!("Failed to send mined block: {}", e);
                    }
                }
                Ok(None) => {
                    // No block found, continue mining
                }
                Err(e) => {
                    warn!("Mining error in worker {}: {}", self.id, e);
                    sleep(Duration::from_secs(1)).await;
                }
            }
        }

        info!("Mining worker {} stopped", self.id);
    }

    async fn mine_block(&self) -> Result<Option<Block>> {
        // Get current block template
        let mut block = self.create_block_template().await?;
        let difficulty = self.consensus.get_current_difficulty().await;
        
        let zrz_hasher = ZrzHash::new(3, difficulty);
        let start_time = Instant::now();
        let mut hashes_computed = 0u64;
        let stats_interval = 10000; // Report stats every 10k hashes

        // Mining loop
        loop {
            // Check if we should stop mining
            if !self.is_mining.load(Ordering::Relaxed) {
                return Ok(None);
            }

            // Try mining with current nonce
            let hash = block.calculate_hash();
            hashes_computed += 1;

            // Check if hash meets difficulty
            if zrz_hasher.meets_difficulty(&hash) {
                block.header.hash = hash;
                return Ok(Some(block));
            }

            // Increment nonce and try again
            block.header.nonce += 1;

            // Report stats periodically
            if hashes_computed % stats_interval == 0 {
                let _ = self.stats_sender.send(stats_interval);
                
                // Check if we need a new block template (every 30 seconds)
                if start_time.elapsed() > Duration::from_secs(30) {
                    debug!("Worker {} getting new block template", self.id);
                    break; // Get new template
                }
            }

            // Prevent busy waiting
            if hashes_computed % 1000 == 0 {
                tokio::task::yield_now().await;
            }
        }

        Ok(None)
    }

    async fn create_block_template(&self) -> Result<Block> {
        let best_block = self.blockchain.get_best_block().await?;
        let height = best_block.header.height + 1;
        let difficulty = self.consensus.get_current_difficulty().await;

        // Get transactions from mempool
        let max_block_size = 900_000; // Leave some room for block header
        let mempool_txs = self.mempool.get_transactions_for_block(max_block_size).await;

        // Create coinbase transaction
        let block_reward = self.calculate_block_reward(height);
        let total_fees: u64 = mempool_txs.iter().map(|tx| tx.fee).sum();
        let coinbase_amount = block_reward + total_fees;
        
        let coinbase_tx = zarza_core::Transaction::coinbase(
            self.mining_address.clone(),
            coinbase_amount,
            height,
        );

        // Combine transactions
        let mut transactions = vec![coinbase_tx];
        transactions.extend(mempool_txs);

        // Create block with worker-specific starting nonce
        let mut block = Block::new(
            best_block.header.hash,
            transactions,
            difficulty,
            height,
        );

        // Set worker-specific starting nonce to avoid collision
        block.header.nonce = (self.id as u64) * 1_000_000;

        Ok(block)
    }

    fn calculate_block_reward(&self, height: u64) -> u64 {
        let config = self.consensus.get_config();
        let halvings = height / config.halving_interval;
        
        if halvings >= 64 {
            return 0;
        }
        
        config.block_reward >> halvings
    }
}

pub struct WorkerStats {
    pub worker_id: usize,
    pub hashes_per_second: u64,
    pub blocks_found: u64,
    pub uptime: Duration,
    pub current_nonce: u64,
}

impl WorkerStats {
    pub fn new(worker_id: usize) -> Self {
        Self {
            worker_id,
            hashes_per_second: 0,
            blocks_found: 0,
            uptime: Duration::from_secs(0),
            current_nonce: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zarza_core::{Config, Storage};
    use tempfile::TempDir;

    #[tokio::test]
    async fn test_worker_creation() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();
        let blockchain = Arc::new(Blockchain::new(storage, config.consensus.clone()).await.unwrap());
        let consensus = Arc::new(ConsensusEngine::new(Arc::clone(&blockchain), config.consensus));
        let mempool = Arc::new(Mempool::new(1000, 100000));
        let is_mining = Arc::new(AtomicBool::new(false));
        let (block_sender, _) = mpsc::unbounded_channel();
        let (stats_sender, _) = mpsc::unbounded_channel();
        
        let worker = MiningWorker::new(
            0,
            blockchain,
            consensus,
            mempool,
            "test_address".to_string(),
            is_mining,
            block_sender,
            stats_sender,
        );
        
        assert_eq!(worker.id, 0);
        assert_eq!(worker.mining_address, "test_address");
    }

    #[tokio::test]
    async fn test_block_template_creation() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();
        let blockchain = Arc::new(Blockchain::new(storage, config.consensus.clone()).await.unwrap());
        let consensus = Arc::new(ConsensusEngine::new(Arc::clone(&blockchain), config.consensus));
        let mempool = Arc::new(Mempool::new(1000, 100000));
        let is_mining = Arc::new(AtomicBool::new(false));
        let (block_sender, _) = mpsc::unbounded_channel();
        let (stats_sender, _) = mpsc::unbounded_channel();
        
        let worker = MiningWorker::new(
            0,
            blockchain,
            consensus,
            mempool,
            "test_address".to_string(),
            is_mining,
            block_sender,
            stats_sender,
        );
        
        let block_template = worker.create_block_template().await.unwrap();
        
        assert!(!block_template.transactions.is_empty());
        assert!(block_template.transactions[0].is_coinbase());
        assert_eq!(block_template.header.height, 1); // Genesis is 0, so next is 1
    }
}