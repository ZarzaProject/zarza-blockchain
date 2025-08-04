use tokio::net::TcpStream;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tracing::{info, warn, error, debug};
use uuid::Uuid;

use crate::message::NetworkMessage;
use zarza_core::error::{Result, ZarzaError};

#[derive(Debug, Clone)]
pub enum PeerEvent {
    Connected(String),
    Disconnected(String),
    MessageReceived(String, NetworkMessage),
    Error(String, String),
}

pub struct Peer {
    pub id: String,
    pub address: SocketAddr,
    pub stream: TcpStream,
    pub last_seen: Instant,
    pub version: Option<u32>,
    pub user_agent: Option<String>,
    pub height: Option<u64>,
    pub is_outbound: bool,
}

impl Peer {
    pub fn new(stream: TcpStream, address: SocketAddr, is_outbound: bool) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            address,
            stream,
            last_seen: Instant::now(),
            version: None,
            user_agent: None,
            height: None,
            is_outbound,
        }
    }

    pub async fn start(
        mut self,
        event_sender: mpsc::UnboundedSender<PeerEvent>,
        mut message_receiver: mpsc::UnboundedReceiver<NetworkMessage>,
    ) {
        info!("Starting peer connection: {} ({})", self.id, self.address);
        
        let peer_id = self.id.clone();
        let _ = event_sender.send(PeerEvent::Connected(peer_id.clone()));

        // Split the stream for concurrent reading and writing
        let (mut reader, mut writer) = self.stream.split();

        // Spawn reading task
        let read_event_sender = event_sender.clone();
        let read_peer_id = peer_id.clone();
        let read_task = tokio::spawn(async move {
            let mut buffer = vec![0u8; 4096];
            
            loop {
                match reader.read(&mut buffer).await {
                    Ok(0) => {
                        debug!("Peer {} disconnected", read_peer_id);
                        break;
                    }
                    Ok(n) => {
                        match NetworkMessage::deserialize(&buffer[..n]) {
                            Ok(message) => {
                                debug!("Received {} from peer {}", message.message_type(), read_peer_id);
                                let _ = read_event_sender.send(PeerEvent::MessageReceived(
                                    read_peer_id.clone(),
                                    message,
                                ));
                            }
                            Err(e) => {
                                warn!("Failed to deserialize message from peer {}: {}", read_peer_id, e);
                            }
                        }
                    }
                    Err(e) => {
                        error!("Error reading from peer {}: {}", read_peer_id, e);
                        let _ = read_event_sender.send(PeerEvent::Error(
                            read_peer_id.clone(),
                            e.to_string(),
                        ));
                        break;
                    }
                }
            }
        });

        // Spawn writing task
        let write_peer_id = peer_id.clone();
        let write_task = tokio::spawn(async move {
            while let Some(message) = message_receiver.recv().await {
                match message.serialize() {
                    Ok(data) => {
                        if let Err(e) = writer.write_all(&data).await {
                            error!("Error writing to peer {}: {}", write_peer_id, e);
                            break;
                        }
                        debug!("Sent {} to peer {}", message.message_type(), write_peer_id);
                    }
                    Err(e) => {
                        error!("Failed to serialize message for peer {}: {}", write_peer_id, e);
                    }
                }
            }
        });

        // Wait for either task to complete
        tokio::select! {
            _ = read_task => {},
            _ = write_task => {},
        }

        let _ = event_sender.send(PeerEvent::Disconnected(peer_id));
    }

    pub fn update_last_seen(&mut self) {
        self.last_seen = Instant::now();
    }

    pub fn is_stale(&self, timeout: Duration) -> bool {
        self.last_seen.elapsed() > timeout
    }

    pub fn set_version_info(&mut self, version: u32, user_agent: String, height: u64) {
        self.version = Some(version);
        self.user_agent = Some(user_agent);
        self.height = Some(height);
    }
}

pub struct PeerManager {
    peers: std::collections::HashMap<String, mpsc::UnboundedSender<NetworkMessage>>,
    event_receiver: mpsc::UnboundedReceiver<PeerEvent>,
    event_sender: mpsc::UnboundedSender<PeerEvent>,
    max_peers: usize,
}

impl PeerManager {
    pub fn new(max_peers: usize) -> Self {
        let (event_sender, event_receiver) = mpsc::unbounded_channel();
        
        Self {
            peers: std::collections::HashMap::new(),
            event_receiver,
            event_sender,
            max_peers,
        }
    }

    pub async fn add_peer(&mut self, peer: Peer) -> Result<()> {
        if self.peers.len() >= self.max_peers {
            return Err(ZarzaError::NetworkError("Max peers reached".to_string()));
        }

        let peer_id = peer.id.clone();
        let (message_sender, message_receiver) = mpsc::unbounded_channel();
        
        // Store the sender for this peer
        self.peers.insert(peer_id.clone(), message_sender);

        // Start the peer in a separate task
        let event_sender = self.event_sender.clone();
        tokio::spawn(async move {
            peer.start(event_sender, message_receiver).await;
        });

        Ok(())
    }

    pub fn remove_peer(&mut self, peer_id: &str) {
        self.peers.remove(peer_id);
    }

    pub fn send_to_peer(&self, peer_id: &str, message: NetworkMessage) -> Result<()> {
        if let Some(sender) = self.peers.get(peer_id) {
            sender.send(message)
                .map_err(|e| ZarzaError::NetworkError(format!("Failed to send message: {}", e)))?;
        }
        Ok(())
    }

    pub fn broadcast(&self, message: NetworkMessage) {
        for sender in self.peers.values() {
            let _ = sender.send(message.clone());
        }
    }

    pub fn get_peer_count(&self) -> usize {
        self.peers.len()
    }

    pub fn get_peer_ids(&self) -> Vec<String> {
        self.peers.keys().cloned().collect()
    }

    pub async fn next_event(&mut self) -> Option<PeerEvent> {
        self.event_receiver.recv().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn test_peer_manager_creation() {
        let peer_manager = PeerManager::new(10);
        assert_eq!(peer_manager.get_peer_count(), 0);
        assert_eq!(peer_manager.max_peers, 10);
    }

    #[tokio::test]
    async fn test_peer_creation() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        
        // Simulate a connection
        let stream = TcpStream::connect(addr).await.unwrap();
        let peer = Peer::new(stream, addr, true);
        
        assert!(!peer.id.is_empty());
        assert_eq!(peer.address, addr);
        assert!(peer.is_outbound);
    }
}