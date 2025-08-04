use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, RwLock};
use tokio::time::sleep;
use tracing::{info, warn, error, debug};

use zarza_core::{Block, Transaction, Blockchain, Mempool};
use zarza_core::error::{Result, ZarzaError};
use zarza_consensus::ConsensusEngine;
use zrzhash::ZrzHash;
use crate::worker::MiningWorker;

pub struct ZarzaMiner {
    blockchain: Arc<Blockchain>,
    consensus: Arc<ConsensusEngine>,
    mempool: Arc<Mempool>,
    mining_address: String,
    thread_count: usize,
    is_mining: Arc<AtomicBool>,
    hash_rate: Arc<AtomicU64>,
    blocks_mined: Arc<AtomicU64>,
    current_block: Arc<RwLock<Option<Block>>>,
}

#[derive(Debug, Clone)]
pub struct MiningStats {
    pub is_mining: bool,
    pub hash_rate: u64, // hashes per second
    pub blocks_mined: u64,
    pub current_difficulty: u64,
    pub threads: usize,
    pub uptime: Duration,
}

impl ZarzaMiner {
    pub fn new(
        blockchain: Arc<Blockchain>,
        consensus: Arc<ConsensusEngine>,
        mempool: Arc<Mempool>,
        mining_address: String,
        thread_count: usize,
    ) -> Self {
        let thread_count = if thread_count == 0 {
            num_cpus::get()
        } else {
            thread_count
        };

        Self {
            blockchain,
            consensus,
            mempool,
            mining_address,
            thread_count,
            is_mining: Arc::new(AtomicBool::new(false)),
            hash_rate: Arc::new(AtomicU64::new(0)),
            blocks_mined: Arc::new(AtomicU64::new(0)),
            current_block: Arc::new(RwLock::new(None)),
        }
    }

    pub async fn start_mining(&self) -> Result<()> {
        if self.is_mining.load(Ordering::Relaxed) {
            return Err(ZarzaError::InvalidTransaction("Already mining".to_string()));
        }

        info!("Starting mining with {} threads to address: {}", self.thread_count, self.mining_address);
        self.is_mining.store(true, Ordering::Relaxed);

        let (block_sender, mut block_receiver) = mpsc::unbounded_channel();
        let (stats_sender, mut stats_receiver) = mpsc::unbounded_channel();

        // Start mining workers
        for worker_id in 0..self.thread_count {
            let worker = MiningWorker::new(
                worker_id,
                Arc::clone(&self.blockchain),
                Arc::clone(&self.consensus),
                Arc::clone(&self.mempool),
                self.mining_address.clone(),
                Arc::clone(&self.is_mining),
                block_sender.clone(),
                stats_sender.clone(),
            );

            tokio::spawn(async move {
                worker.start().await;
            });
        }

        // Start stats collector
        self.start_stats_collector(stats_receiver).await;

        // Start block template updater
        self.start_block_template_updater().await;

        // Handle mined blocks
        while let Some(block) = block_receiver.recv().await {
            if let Err(e) = self.handle_mined_block(block).await {
                error!("Failed to handle mined block: {}", e);
            }
        }

        Ok(())
    }

    pub fn stop_mining(&self) {
        info!("Stopping mining");
        self.is_mining.store(false, Ordering::Relaxed);
    }

    async fn handle_mined_block(&self, block: Block) -> Result<()> {
        info!("Block mined! Hash: {}, Height: {}", block.header.hash, block.header.height);

        // Validate and add block to blockchain
        match self.consensus.validate_and_add_block(block.clone()).await {
            Ok(()) => {
                self.blocks_mined.fetch_add(1, Ordering::Relaxed);
                info!("Successfully added mined block to blockchain");
                
                // Broadcast block to network would happen here
                // self.network.broadcast_block(block).await?;
                
                Ok(())
            }
            Err(e) => {
                warn!("Mined block validation failed: {}", e);
                Err(e)
            }
        }
    }

    async fn start_stats_collector(&self, mut stats_receiver: mpsc::UnboundedReceiver<u64>) {
        let hash_rate = Arc::clone(&self.hash_rate);
        
        tokio::spawn(async move {
            let mut total_hashes = 0u64;
            let mut last_update = Instant::now();
            
            while let Some(hashes) = stats_receiver.recv().await {
                total_hashes += hashes;
                
                let now = Instant::now();
                if now.duration_since(last_update) >= Duration::from_secs(10) {
                    let elapsed = now.duration_since(last_update).as_secs();
                    if elapsed > 0 {
                        let current_hash_rate = total_hashes / elapsed;
                        hash_rate.store(current_hash_rate, Ordering::Relaxed);
                        
                        debug!("Hash rate: {} H/s", current_hash_rate);
                        total_hashes = 0;
                        last_update = now;
                    }
                }
            }
        });
    }

    async fn start_block_template_updater(&self) {
        let blockchain = Arc::clone(&self.blockchain);
        let mempool = Arc::clone(&self.mempool);
        let consensus = Arc::clone(&self.consensus);
        let current_block = Arc::clone(&self.current_block);
        let mining_address = self.mining_address.clone();
        let is_mining = Arc::clone(&self.is_mining);

        tokio::spawn(async move {
            while is_mining.load(Ordering::Relaxed) {
                match Self::create_block_template(
                    &blockchain,
                    &mempool,
                    &consensus,
                    &mining_address,
                ).await {
                    Ok(block) => {
                        *current_block.write().await = Some(block);
                    }
                    Err(e) => {
                        error!("Failed to create block template: {}", e);
                    }
                }

                sleep(Duration::from_secs(30)).await; // Update template every 30 seconds
            }
        });
    }

    async fn create_block_template(
        blockchain: &Arc<Blockchain>,
        mempool: &Arc<Mempool>,
        consensus: &Arc<ConsensusEngine>,
        mining_address: &str,
    ) -> Result<Block> {
        let best_block = blockchain.get_best_block().await?;
        let height = best_block.header.height + 1;
        let difficulty = consensus.get_current_difficulty().await;

        // Get transactions from mempool
        let max_block_size = 1_000_000; // 1MB
        let mempool_txs = mempool.get_transactions_for_block(max_block_size).await;

        // Create coinbase transaction
        let block_reward = consensus.get_config().block_reward;
        let total_fees: u64 = mempool_txs.iter().map(|tx| tx.fee).sum();
        let coinbase_amount = block_reward + total_fees;
        
        let coinbase_tx = Transaction::coinbase(
            mining_address.to_string(),
            coinbase_amount,
            height,
        );

        // Combine coinbase with mempool transactions
        let mut transactions = vec![coinbase_tx];
        transactions.extend(mempool_txs);

        // Create block
        let block = Block::new(
            best_block.header.hash,
            transactions,
            difficulty,
            height,
        );

        Ok(block)
    }

    pub async fn get_current_block_template(&self) -> Option<Block> {
        self.current_block.read().await.clone()
    }

    pub fn get_mining_stats(&self) -> MiningStats {
        MiningStats {
            is_mining: self.is_mining.load(Ordering::Relaxed),
            hash_rate: self.hash_rate.load(Ordering::Relaxed),
            blocks_mined: self.blocks_mined.load(Ordering::Relaxed),
            current_difficulty: 0, // Would get from consensus
            threads: self.thread_count,
            uptime: Duration::from_secs(0), // Would track actual uptime
        }
    }

    pub fn is_mining(&self) -> bool {
        self.is_mining.load(Ordering::Relaxed)
    }

    pub fn get_hash_rate(&self) -> u64 {
        self.hash_rate.load(Ordering::Relaxed)
    }

    pub fn get_blocks_mined(&self) -> u64 {
        self.blocks_mined.load(Ordering::Relaxed)
    }

    pub async fn set_mining_address(&mut self, address: String) -> Result<()> {
        if !zarza_core::crypto::validate_address(&address) {
            return Err(ZarzaError::InvalidTransaction("Invalid mining address".to_string()));
        }
        
        self.mining_address = address;
        info!("Mining address updated to: {}", self.mining_address);
        Ok(())
    }

    pub fn set_thread_count(&mut self, thread_count: usize) {
        let new_count = if thread_count == 0 {
            num_cpus::get()
        } else {
            thread_count
        };

        if new_count != self.thread_count {
            info!("Thread count updated from {} to {}", self.thread_count, new_count);
            self.thread_count = new_count;
            
            // If mining, restart with new thread count
            if self.is_mining() {
                warn!("Thread count changed while mining. Restart mining to apply changes.");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zarza_core::{Config, Storage};
    use tempfile::TempDir;

    #[tokio::test]
    async fn test_miner_creation() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();
        let blockchain = Arc::new(Blockchain::new(storage, config.consensus.clone()).await.unwrap());
        let consensus = Arc::new(ConsensusEngine::new(Arc::clone(&blockchain), config.consensus));
        let mempool = Arc::new(Mempool::new(1000, 100000));
        
        let miner = ZarzaMiner::new(
            blockchain,
            consensus,
            mempool,
            "test_address".to_string(),
            1,
        );
        
        assert!(!miner.is_mining());
        assert_eq!(miner.get_hash_rate(), 0);
        assert_eq!(miner.get_blocks_mined(), 0);
    }

    #[tokio::test]
    async fn test_mining_stats() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();
        let blockchain = Arc::new(Blockchain::new(storage, config.consensus.clone()).await.unwrap());
        let consensus = Arc::new(ConsensusEngine::new(Arc::clone(&blockchain), config.consensus));
        let mempool = Arc::new(Mempool::new(1000, 100000));
        
        let miner = ZarzaMiner::new(
            blockchain,
            consensus,
            mempool,
            "test_address".to_string(),
            4,
        );
        
        let stats = miner.get_mining_stats();
        assert!(!stats.is_mining);
        assert_eq!(stats.threads, 4);
        assert_eq!(stats.blocks_mined, 0);
    }
}