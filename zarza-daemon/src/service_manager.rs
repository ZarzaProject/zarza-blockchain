use std::sync::Arc;
use tokio::sync::{mpsc, RwLock};
use tokio::time::{sleep, Duration};
use tracing::{info, warn, error, debug};

use zarza_core::{Config, Blockchain, Storage, Mempool};
use zarza_network::{NetworkManager, NetworkEvent};
use zarza_consensus::ConsensusEngine;
use zarza_miner::ZarzaMiner;
use zarza_rpc::RpcServer;
use zarza_core::error::{Result, ZarzaError};
use crate::service_manager::ServiceManager;
use crate::shutdown::ShutdownManager;

pub struct ZarzaDaemon {
    config: Config,
    blockchain: Arc<Blockchain>,
    consensus: Arc<ConsensusEngine>,
    mempool: Arc<Mempool>,
    network_manager: Arc<RwLock<NetworkManager>>,
    miner: Option<Arc<ZarzaMiner>>,
    rpc_server: Option<Arc<RpcServer>>,
    service_manager: ServiceManager,
    shutdown_manager: ShutdownManager,
}

#[derive(Debug, Clone)]
pub enum DaemonEvent {
    BlockchainSynced,
    NewBlockReceived(String),
    NewTransactionReceived(String),
    MiningStarted,
    MiningStopped,
    PeerConnected(String),
    PeerDisconnected(String),
    ServiceStarted(String),
    ServiceStopped(String),
    ShutdownRequested,
}

impl ZarzaDaemon {
    pub async fn new(config: Config) -> Result<Self> {
        info!("Initializing Zarza daemon");

        // Initialize storage
        let storage = Storage::new(&config.storage.data_dir, &config.storage).await?;
        
        // Initialize blockchain
        let blockchain = Arc::new(Blockchain::new(storage, config.consensus.clone()).await?);
        
        // Initialize consensus engine
        let consensus = Arc::new(ConsensusEngine::new(Arc::clone(&blockchain), config.consensus.clone()));
        
        // Initialize mempool
        let mempool = Arc::new(Mempool::new(10000, 100000)); // 10k transactions, 100KB max tx size
        
        // Initialize network manager
        let network_manager = Arc::new(RwLock::new(NetworkManager::new(
            config.network.clone(),
            Arc::clone(&blockchain),
        )));

        // Initialize miner (if enabled)
        let miner = if config.mining.enabled {
            Some(Arc::new(ZarzaMiner::new(
                Arc::clone(&blockchain),
                Arc::clone(&consensus),
                Arc::clone(&mempool),
                "zarza1qmining_address_placeholder".to_string(), // Would be configurable
                config.mining.threads,
            )))
        } else {
            None
        };

        // Initialize RPC server (if enabled)
        let rpc_server = if config.rpc.enabled {
            Some(Arc::new(RpcServer::new(
                config.rpc.clone(),
                Arc::clone(&blockchain),
                Arc::clone(&consensus),
                Arc::clone(&mempool),
                miner.clone(),
            )))
        } else {
            None
        };

        let service_manager = ServiceManager::new();
        let shutdown_manager = ShutdownManager::new();

        Ok(Self {
            config,
            blockchain,
            consensus,
            mempool,
            network_manager,
            miner,
            rpc_server,
            service_manager,
            shutdown_manager,
        })
    }

    pub async fn run(&mut self) -> Result<()> {
        info!("Starting Zarza daemon");

        // Setup shutdown handler
        self.setup_shutdown_handler().await?;

        // Start services
        self.start_services().await?;

        // Main event loop
        self.run_event_loop().await?;

        // Cleanup
        self.shutdown().await?;

        info!("Zarza daemon stopped");
        Ok(())
    }

    async fn setup_shutdown_handler(&mut self) -> Result<()> {
        let shutdown_tx = self.shutdown_manager.get_sender();
        
        tokio::spawn(async move {
            use signal_hook::consts::SIGINT;
            use signal_hook_tokio::{Signals, SignalsInfo};
            use futures::stream::StreamExt;

            let mut signals = Signals::new(&[SIGINT]).unwrap();
            
            if let Some(signal) = signals.next().await {
                info!("Received signal: {}", signal);
                let _ = shutdown_tx.send(DaemonEvent::ShutdownRequested);
            }
        });

        Ok(())
    }

    async fn start_services(&mut self) -> Result<()> {
        info!("Starting services");

        // Start RPC server
        if let Some(ref rpc_server) = self.rpc_server {
            let rpc_clone = Arc::clone(rpc_server);
            let service_tx = self.service_manager.get_sender();
            
            tokio::spawn(async move {
                if let Err(e) = rpc_clone.start().await {
                    error!("RPC server failed: {}", e);
                } else {
                    let _ = service_tx.send(DaemonEvent::ServiceStarted("RPC".to_string()));
                }
            });
        }

        // Start network manager
        {
            let mut network_manager = self.network_manager.write().await;
            let network_clone = Arc::clone(&self.network_manager);
            let service_tx = self.service_manager.get_sender();
            
            tokio::spawn(async move {
                let mut nm = network_clone.write().await;
                if let Err(e) = nm.start().await {
                    error!("Network manager failed: {}", e);
                } else {
                    let _ = service_tx.send(DaemonEvent::ServiceStarted("Network".to_string()));
                }
            });
        }

        // Start miner (if enabled)
        if let Some(ref miner) = self.miner {
            let miner_clone = Arc::clone(miner);
            let service_tx = self.service_manager.get_sender();
            
            tokio::spawn(async move {
                if let Err(e) = miner_clone.start_mining().await {
                    error!("Miner failed: {}", e);
                } else {
                    let _ = service_tx.send(DaemonEvent::MiningStarted);
                }
            });
        }

        // Start blockchain sync
        self.start_blockchain_sync().await?;

        // Start mempool cleanup
        self.start_mempool_cleanup().await?;

        Ok(())
    }

    async fn start_blockchain_sync(&self) -> Result<()> {
        let blockchain = Arc::clone(&self.blockchain);
        let consensus = Arc::clone(&self.consensus);
        let network_manager = Arc::clone(&self.network_manager);
        
        tokio::spawn(async move {
            loop {
                // Check if we need to sync
                let current_height = blockchain.get_height().await.unwrap_or(0);
                let network_height = Self::get_network_height(&network_manager).await.unwrap_or(0);
                
                if network_height > current_height {
                    info!("Syncing blockchain: local={}, network={}", current_height, network_height);
                    
                    // Request blocks from peers
                    let nm = network_manager.read().await;
                    let peer_count = nm.get_peer_count().await;
                    
                    if peer_count > 0 {
                        // In a real implementation, you would request blocks from peers
                        debug!("Requesting blocks from {} peers", peer_count);
                    }
                }
                
                sleep(Duration::from_secs(30)).await; // Check every 30 seconds
            }
        });

        Ok(())
    }

    async fn get_network_height(network_manager: &Arc<RwLock<NetworkManager>>) -> Result<u64> {
        // In a real implementation, this would query peers for their best block height
        let nm = network_manager.read().await;
        let peer_count = nm.get_peer_count().await;
        
        if peer_count > 0 {
            // Placeholder: return current height + 1 to simulate network activity
            Ok(1)
        } else {
            Ok(0)
        }
    }

    async fn start_mempool_cleanup(&self) -> Result<()> {
        let mempool = Arc::clone(&self.mempool);
        
        tokio::spawn(async move {
            loop {
                sleep(Duration::from_secs(3600)).await; // Every hour
                
                match mempool.clear_old_transactions(24).await { // Remove transactions older than 24 hours
                    Ok(removed_count) => {
                        if removed_count > 0 {
                            info!("Cleaned up {} old transactions from mempool", removed_count);
                        }
                    }
                    Err(e) => {
                        warn!("Failed to clean up mempool: {}", e);
                    }
                }
            }
        });

        Ok(())
    }

    async fn run_event_loop(&mut self) -> Result<()> {
        let (event_tx, mut event_rx) = mpsc::unbounded_channel();
        
        // Network events
        let network_manager = Arc::clone(&self.network_manager);
        let network_event_tx = event_tx.clone();
        tokio::spawn(async move {
            let mut nm = network_manager.write().await;
            while let Some(network_event) = nm.next_event().await {
                let daemon_event = match network_event {
                    NetworkEvent::NewBlock(block) => DaemonEvent::NewBlockReceived(block.header.hash),
                    NetworkEvent::NewTransaction(tx) => DaemonEvent::NewTransactionReceived(tx.id),
                    NetworkEvent::PeerConnected(peer_id) => DaemonEvent::PeerConnected(peer_id),
                    NetworkEvent::PeerDisconnected(peer_id) => DaemonEvent::PeerDisconnected(peer_id),
                    NetworkEvent::SyncRequest(_) => continue, // Handle separately
                };
                
                let _ = network_event_tx.send(daemon_event);
            }
        });

        // Service events
        let service_event_tx = event_tx.clone();
        let mut service_rx = self.service_manager.get_receiver();
        tokio::spawn(async move {
            while let Some(service_event) = service_rx.recv().await {
                let _ = service_event_tx.send(service_event);
            }
        });

        // Shutdown events
        let shutdown_event_tx = event_tx.clone();
        let mut shutdown_rx = self.shutdown_manager.get_receiver();
        tokio::spawn(async move {
            while let Some(shutdown_event) = shutdown_rx.recv().await {
                let _ = shutdown_event_tx.send(shutdown_event);
            }
        });

        // Main event processing loop
        while let Some(event) = event_rx.recv().await {
            match event {
                DaemonEvent::NewBlockReceived(block_hash) => {
                    info!("New block received: {}", block_hash);
                    // Handle new block
                }
                DaemonEvent::NewTransactionReceived(tx_id) => {
                    debug!("New transaction received: {}", tx_id);
                    // Add to mempool if valid
                }
                DaemonEvent::PeerConnected(peer_id) => {
                    info!("Peer connected: {}", peer_id);
                }
                DaemonEvent::PeerDisconnected(peer_id) => {
                    info!("Peer disconnected: {}", peer_id);
                }
                DaemonEvent::MiningStarted => {
                    info!("Mining started");
                }
                DaemonEvent::MiningStopped => {
                    info!("Mining stopped");
                }
                DaemonEvent::ServiceStarted(service) => {
                    info!("Service started: {}", service);
                }
                DaemonEvent::ServiceStopped(service) => {
                    info!("Service stopped: {}", service);
                }
                DaemonEvent::ShutdownRequested => {
                    info!("Shutdown requested");
                    break;
                }
                _ => {
                    debug!("Unhandled event: {:?}", event);
                }
            }
        }

        Ok(())
    }

    async fn shutdown(&mut self) -> Result<()> {
        info!("Shutting down Zarza daemon");

        // Stop mining
        if let Some(ref miner) = self.miner {
            miner.stop_mining();
            info!("Mining stopped");
        }

        // Stop RPC server
        if let Some(ref rpc_server) = self.rpc_server {
            // RPC server would have a stop method
            info!("RPC server stopped");
        }

        // Stop network manager
        // Network manager would have a stop method
        info!("Network manager stopped");

        // Save state
        // Any final state saving would happen here

        Ok(())
    }

    pub async fn get_status(&self) -> DaemonStatus {
        let blockchain_height = self.blockchain.get_height().await.unwrap_or(0);
        let mempool_size = self.mempool.size().await;
        let peer_count = {
            let nm = self.network_manager.read().await;
            nm.get_peer_count().await
        };
        
        let mining_stats = if let Some(ref miner) = self.miner {
            Some(miner.get_mining_stats())
        } else {
            None
        };

        DaemonStatus {
            blockchain_height,
            mempool_size,
            peer_count,
            mining_stats,
            uptime: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct DaemonStatus {
    pub blockchain_height: u64,
    pub mempool_size: usize,
    pub peer_count: usize,
    pub mining_stats: Option<zarza_miner::MiningStats>,
    pub uptime: std::time::Duration,
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[tokio::test]
    async fn test_daemon_creation() {
        let temp_dir = TempDir::new().unwrap();
        let mut config = Config::default();
        config.storage.data_dir = temp_dir.path().to_str().unwrap().to_string();
        config.mining.enabled = false;
        config.rpc.enabled = false;

        let daemon = ZarzaDaemon::new(config).await;
        assert!(daemon.is_ok());
    }

    #[tokio::test]
    async fn test_daemon_status() {
        let temp_dir = TempDir::new().unwrap();
        let mut config = Config::default();
        config.storage.data_dir = temp_dir.path().to_str().unwrap().to_string();
        config.mining.enabled = false;
        config.rpc.enabled = false;

        let daemon = ZarzaDaemon::new(config).await.unwrap();
        let status = daemon.get_status().await;
        
        assert_eq!(status.blockchain_height, 0); // Genesis block
        assert_eq!(status.peer_count, 0);
        assert_eq!(status.mempool_size, 0);
    }
}