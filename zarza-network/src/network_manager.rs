use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, RwLock};
use tokio::time::{interval, Duration};
use tracing::{info, warn, error, debug};

use crate::peer::{Peer, PeerManager, PeerEvent};
use crate::message::{NetworkMessage, VersionMessage};
use crate::discovery::PeerDiscovery;
use zarza_core::{Block, Transaction, Blockchain};
use zarza_core::config::NetworkConfig;
use zarza_core::error::{Result, ZarzaError};

pub struct NetworkManager {
    config: NetworkConfig,
    peer_manager: Arc<RwLock<PeerManager>>,
    discovery: Arc<RwLock<PeerDiscovery>>,
    blockchain: Arc<Blockchain>,
    event_sender: mpsc::UnboundedSender<NetworkEvent>,
    event_receiver: mpsc::UnboundedReceiver<NetworkEvent>,
}

#[derive(Debug, Clone)]
pub enum NetworkEvent {
    NewBlock(Block),
    NewTransaction(Transaction),
    PeerConnected(String),
    PeerDisconnected(String),
    SyncRequest(String), // peer_id
}

impl NetworkManager {
    pub fn new(
        config: NetworkConfig,
        blockchain: Arc<Blockchain>,
    ) -> Self {
        let peer_manager = Arc::new(RwLock::new(PeerManager::new(config.max_peers)));
        let discovery = Arc::new(RwLock::new(PeerDiscovery::new(config.bootstrap_nodes.clone())));
        let (event_sender, event_receiver) = mpsc::unbounded_channel();

        Self {
            config,
            peer_manager,
            discovery,
            blockchain,
            event_sender,
            event_receiver,
        }
    }

    pub async fn start(&mut self) -> Result<()> {
        info!("Starting network manager on {}:{}", self.config.listen_addr, self.config.port);

        // Start listening for incoming connections
        let listen_addr = format!("{}:{}", self.config.listen_addr, self.config.port);
        let listener = TcpListener::bind(&listen_addr).await
            .map_err(|e| ZarzaError::NetworkError(format!("Failed to bind to {}: {}", listen_addr, e)))?;

        info!("Network manager listening on {}", listen_addr);

        // Start peer discovery
        self.start_peer_discovery().await;

        // Start connection maintenance
        self.start_connection_maintenance().await;

        // Start event processing
        self.start_event_processing().await;

        // Accept incoming connections
        loop {
            match listener.accept().await {
                Ok((stream, addr)) => {
                    info!("Incoming connection from {}", addr);
                    if let Err(e) = self.handle_incoming_connection(stream, addr).await {
                        warn!("Failed to handle incoming connection from {}: {}", addr, e);
                    }
                }
                Err(e) => {
                    error!("Failed to accept connection: {}", e);
                }
            }
        }
    }

    async fn handle_incoming_connection(&self, stream: TcpStream, addr: SocketAddr) -> Result<()> {
        let peer = Peer::new(stream, addr, false);
        let mut peer_manager = self.peer_manager.write().await;
        peer_manager.add_peer(peer).await?;
        Ok(())
    }

    async fn start_peer_discovery(&self) {
        let discovery = Arc::clone(&self.discovery);
        let peer_manager = Arc::clone(&self.peer_manager);
        let config = self.config.clone();

        tokio::spawn(async move {
            let mut interval = interval(Duration::from_secs(300)); // 5 minutes

            loop {
                interval.tick().await;

                let current_peer_count = {
                    let pm = peer_manager.read().await;
                    pm.get_peer_count()
                };

                if current_peer_count < config.max_peers {
                    let mut disc = discovery.write().await;
                    match disc.discover_peers().await {
                        Ok(new_peers) => {
                            for peer_addr in new_peers.iter().take(config.max_peers - current_peer_count) {
                                if let Err(e) = Self::connect_to_peer(peer_addr, &peer_manager).await {
                                    debug!("Failed to connect to discovered peer {}: {}", peer_addr, e);
                                }
                            }
                        }
                        Err(e) => {
                            warn!("Peer discovery failed: {}", e);
                        }
                    }
                }
            }
        });
    }

    async fn connect_to_peer(
        addr: &SocketAddr,
        peer_manager: &Arc<RwLock<PeerManager>>,
    ) -> Result<()> {
        let stream = TcpStream::connect(addr).await
            .map_err(|e| ZarzaError::NetworkError(format!("Failed to connect to {}: {}", addr, e)))?;

        let peer = Peer::new(stream, *addr, true);
        let mut pm = peer_manager.write().await;
        pm.add_peer(peer).await?;

        info!("Connected to peer {}", addr);
        Ok(())
    }

    async fn start_connection_maintenance(&self) {
        let peer_manager = Arc::clone(&self.peer_manager);
        
        tokio::spawn(async move {
            let mut interval = interval(Duration::from_secs(60)); // 1 minute

            loop {
                interval.tick().await;
                
                let mut pm = peer_manager.write().await;
                
                // Send ping messages to all peers
                let ping_message = NetworkMessage::Ping(rand::random());
                pm.broadcast(ping_message);
                
                // In a real implementation, you would also:
                // - Remove stale peers
                // - Check for failed connections
                // - Maintain minimum peer count
            }
        });
    }

    async fn start_event_processing(&self) {
        let peer_manager = Arc::clone(&self.peer_manager);
        let blockchain = Arc::clone(&self.blockchain);
        let event_sender = self.event_sender.clone();

        tokio::spawn(async move {
            let mut pm = peer_manager.write().await;
            
            while let Some(event) = pm.next_event().await {
                match event {
                    PeerEvent::Connected(peer_id) => {
                        info!("Peer connected: {}", peer_id);
                        let _ = event_sender.send(NetworkEvent::PeerConnected(peer_id));
                    }
                    PeerEvent::Disconnected(peer_id) => {
                        info!("Peer disconnected: {}", peer_id);
                        pm.remove_peer(&peer_id);
                        let _ = event_sender.send(NetworkEvent::PeerDisconnected(peer_id));
                    }
                    PeerEvent::MessageReceived(peer_id, message) => {
                        if let Err(e) = Self::handle_peer_message(&peer_id, message, &mut pm, &blockchain, &event_sender).await {
                            warn!("Failed to handle message from peer {}: {}", peer_id, e);
                        }
                    }
                    PeerEvent::Error(peer_id, error) => {
                        warn!("Peer {} error: {}", peer_id, error);
                        pm.remove_peer(&peer_id);
                    }
                }
            }
        });
    }

    async fn handle_peer_message(
        peer_id: &str,
        message: NetworkMessage,
        peer_manager: &mut PeerManager,
        blockchain: &Arc<Blockchain>,
        event_sender: &mpsc::UnboundedSender<NetworkEvent>,
    ) -> Result<()> {
        match message {
            NetworkMessage::Version(version_msg) => {
                debug!("Received version message from peer {}", peer_id);
                
                // Send version acknowledgment
                let verack = NetworkMessage::VersionAck;
                peer_manager.send_to_peer(peer_id, verack)?;
                
                // Send our version
                let our_version = VersionMessage::new(
                    "0.0.0.0:0".to_string(), // Would be actual addresses
                    "0.0.0.0:0".to_string(),
                    blockchain.get_height().await.unwrap_or(0),
                );
                let version_response = NetworkMessage::Version(our_version);
                peer_manager.send_to_peer(peer_id, version_response)?;
            }
            NetworkMessage::VersionAck => {
                debug!("Received version ack from peer {}", peer_id);
                // Handshake complete
            }
            NetworkMessage::NewBlock(block) => {
                info!("Received new block from peer {}: {}", peer_id, block.header.hash);
                let _ = event_sender.send(NetworkEvent::NewBlock(block));
            }
            NetworkMessage::NewTransaction(transaction) => {
                debug!("Received new transaction from peer {}: {}", peer_id, transaction.id);
                let _ = event_sender.send(NetworkEvent::NewTransaction(transaction));
            }
            NetworkMessage::GetBlocks(get_blocks_msg) => {
                debug!("Received getblocks request from peer {}", peer_id);
                
                // Find blocks to send
                let mut blocks = Vec::new();
                let current_height = blockchain.get_height().await.unwrap_or(0);
                
                // Simple implementation: send up to 500 blocks
                for height in 0..=current_height.min(500) {
                    if let Ok(block) = blockchain.get_block_by_height(height).await {
                        blocks.push(block);
                    }
                }
                
                let blocks_message = NetworkMessage::Blocks(blocks);
                peer_manager.send_to_peer(peer_id, blocks_message)?;
            }
            NetworkMessage::Blocks(blocks) => {
                info!("Received {} blocks from peer {}", blocks.len(), peer_id);
                
                for block in blocks {
                    if let Err(e) = blockchain.add_block(block).await {
                        warn!("Failed to add block from peer {}: {}", peer_id, e);
                    }
                }
            }
            NetworkMessage::Ping(nonce) => {
                debug!("Received ping from peer {}", peer_id);
                let pong = NetworkMessage::Pong(nonce);
                peer_manager.send_to_peer(peer_id, pong)?;
            }
            NetworkMessage::Pong(_nonce) => {
                debug!("Received pong from peer {}", peer_id);
                // Update peer's last seen time
            }
            NetworkMessage::GetPeers => {
                debug!("Received getpeers request from peer {}", peer_id);
                
                // Send known peer addresses
                let peers = vec![]; // Would get from discovery
                let peers_message = NetworkMessage::Peers(peers);
                peer_manager.send_to_peer(peer_id, peers_message)?;
            }
            NetworkMessage::Peers(peers) => {
                debug!("Received {} peer addresses from peer {}", peers.len(), peer_id);
                // Would add to discovery
            }
            NetworkMessage::GetMempool => {
                debug!("Received getmempool request from peer {}", peer_id);
                // Would send mempool transactions
            }
            NetworkMessage::MempoolTransactions(transactions) => {
                debug!("Received {} mempool transactions from peer {}", transactions.len(), peer_id);
                
                for transaction in transactions {
                    let _ = event_sender.send(NetworkEvent::NewTransaction(transaction));
                }
            }
            NetworkMessage::Error(error) => {
                warn!("Received error from peer {}: {}", peer_id, error);
            }
        }

        Ok(())
    }

    pub async fn broadcast_block(&self, block: Block) -> Result<()> {
        let peer_manager = self.peer_manager.read().await;
        let message = NetworkMessage::NewBlock(block);
        peer_manager.broadcast(message);
        Ok(())
    }

    pub async fn broadcast_transaction(&self, transaction: Transaction) -> Result<()> {
        let peer_manager = self.peer_manager.read().await;
        let message = NetworkMessage::NewTransaction(transaction);
        peer_manager.broadcast(message);
        Ok(())
    }

    pub async fn get_peer_count(&self) -> usize {
        let peer_manager = self.peer_manager.read().await;
        peer_manager.get_peer_count()
    }

    pub async fn next_event(&mut self) -> Option<NetworkEvent> {
        self.event_receiver.recv().await
    }

    pub async fn request_blocks_from_peer(&self, peer_id: &str, start_height: u64) -> Result<()> {
        let peer_manager = self.peer_manager.read().await;
        
        // Create block locator (simplified)
        let mut block_locator = Vec::new();
        if let Ok(block) = self.blockchain.get_block_by_height(start_height).await {
            block_locator.push(block.header.hash);
        }
        
        let get_blocks_msg = crate::message::GetBlocksMessage::new(
            block_locator,
            "0".repeat(64), // No stop hash
        );
        
        let message = NetworkMessage::GetBlocks(get_blocks_msg);
        peer_manager.send_to_peer(peer_id, message)?;
        
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zarza_core::config::Config;
    use zarza_core::storage::Storage;
    use tempfile::TempDir;

    #[tokio::test]
    async fn test_network_manager_creation() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();
        let blockchain = Arc::new(Blockchain::new(storage, config.consensus).await.unwrap());
        
        let network_manager = NetworkManager::new(config.network, blockchain);
        
        assert_eq!(network_manager.get_peer_count().await, 0);
    }
}