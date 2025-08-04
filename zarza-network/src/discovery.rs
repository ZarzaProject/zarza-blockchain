use std::collections::HashSet;
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::net::{TcpStream, ToSocketAddrs};
use tokio::time::sleep;
use tracing::{info, warn, error, debug};
use rand::seq::SliceRandom;

use zarza_core::error::{Result, ZarzaError};

pub struct PeerDiscovery {
    known_peers: HashSet<SocketAddr>,
    bootstrap_nodes: Vec<String>,
    last_discovery: Instant,
    discovery_interval: Duration,
}

impl PeerDiscovery {
    pub fn new(bootstrap_nodes: Vec<String>) -> Self {
        Self {
            known_peers: HashSet::new(),
            bootstrap_nodes,
            last_discovery: Instant::now() - Duration::from_secs(3600), // Force initial discovery
            discovery_interval: Duration::from_secs(300), // 5 minutes
        }
    }

    pub async fn discover_peers(&mut self) -> Result<Vec<SocketAddr>> {
        if self.last_discovery.elapsed() < self.discovery_interval {
            return Ok(Vec::new());
        }

        info!("Starting peer discovery");
        let mut new_peers = Vec::new();

        // Try bootstrap nodes first
        for bootstrap_node in &self.bootstrap_nodes {
            match self.connect_and_get_peers(bootstrap_node).await {
                Ok(peers) => {
                    for peer in peers {
                        if self.known_peers.insert(peer) {
                            new_peers.push(peer);
                            debug!("Discovered new peer: {}", peer);
                        }
                    }
                }
                Err(e) => {
                    warn!("Failed to connect to bootstrap node {}: {}", bootstrap_node, e);
                }
            }
        }

        // Try some known peers for more peer addresses
        let mut known_peers_vec: Vec<SocketAddr> = self.known_peers.iter().cloned().collect();
        known_peers_vec.shuffle(&mut rand::thread_rng());

        for peer_addr in known_peers_vec.iter().take(5) {
            match self.connect_and_get_peers(&peer_addr.to_string()).await {
                Ok(peers) => {
                    for peer in peers {
                        if self.known_peers.insert(peer) {
                            new_peers.push(peer);
                            debug!("Discovered new peer from {}: {}", peer_addr, peer);
                        }
                    }
                }
                Err(e) => {
                    debug!("Failed to get peers from {}: {}", peer_addr, e);
                }
            }
        }

        self.last_discovery = Instant::now();
        info!("Peer discovery completed. Found {} new peers", new_peers.len());
        
        Ok(new_peers)
    }

    async fn connect_and_get_peers(&self, address: &str) -> Result<Vec<SocketAddr>> {
        // Parse the address
        let socket_addr = address.to_socket_addrs().await
            .map_err(|e| ZarzaError::NetworkError(format!("Invalid address {}: {}", address, e)))?
            .next()
            .ok_or(ZarzaError::NetworkError(format!("No valid address for {}", address)))?;

        // Try to connect with timeout
        let stream = tokio::time::timeout(
            Duration::from_secs(10),
            TcpStream::connect(socket_addr)
        ).await
            .map_err(|_| ZarzaError::NetworkError("Connection timeout".to_string()))?
            .map_err(|e| ZarzaError::NetworkError(format!("Connection failed: {}", e)))?;

        // In a real implementation, you would:
        // 1. Send a GetPeers message
        // 2. Wait for Peers response
        // 3. Parse the peer addresses
        
        // For now, we'll return an empty list
        // This would be implemented with the full protocol
        Ok(Vec::new())
    }

    pub fn add_peer(&mut self, addr: SocketAddr) {
        self.known_peers.insert(addr);
    }

    pub fn remove_peer(&mut self, addr: &SocketAddr) {
        self.known_peers.remove(addr);
    }

    pub fn get_random_peers(&self, count: usize) -> Vec<SocketAddr> {
        let mut peers: Vec<SocketAddr> = self.known_peers.iter().cloned().collect();
        peers.shuffle(&mut rand::thread_rng());
        peers.into_iter().take(count).collect()
    }

    pub fn get_peer_count(&self) -> usize {
        self.known_peers.len()
    }

    pub fn get_all_peers(&self) -> Vec<SocketAddr> {
        self.known_peers.iter().cloned().collect()
    }

    pub async fn start_discovery_loop(&mut self) {
        info!("Starting peer discovery loop");
        
        loop {
            if let Err(e) = self.discover_peers().await {
                error!("Peer discovery failed: {}", e);
            }
            
            sleep(self.discovery_interval).await;
        }
    }
}

pub struct DNSSeeder {
    dns_seeds: Vec<String>,
}

impl DNSSeeder {
    pub fn new() -> Self {
        Self {
            dns_seeds: vec![
                "seed1.zarza.network".to_string(),
                "seed2.zarza.network".to_string(),
                "seed3.zarza.network".to_string(),
            ],
        }
    }

    pub async fn get_seed_peers(&self) -> Result<Vec<SocketAddr>> {
        let mut peers = Vec::new();

        for seed in &self.dns_seeds {
            match self.resolve_dns_seed(seed).await {
                Ok(seed_peers) => {
                    peers.extend(seed_peers);
                    info!("Resolved {} peers from DNS seed {}", seed_peers.len(), seed);
                }
                Err(e) => {
                    warn!("Failed to resolve DNS seed {}: {}", seed, e);
                }
            }
        }

        Ok(peers)
    }

    async fn resolve_dns_seed(&self, seed: &str) -> Result<Vec<SocketAddr>> {
        // In a real implementation, you would:
        // 1. Perform DNS lookup for the seed domain
        // 2. Parse the returned IP addresses
        // 3. Convert to SocketAddr with default port
        
        // For now, return empty list
        // This would use tokio::net::lookup_host or similar
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_peer_discovery_creation() {
        let bootstrap_nodes = vec!["127.0.0.1:8333".to_string()];
        let discovery = PeerDiscovery::new(bootstrap_nodes.clone());
        
        assert_eq!(discovery.bootstrap_nodes, bootstrap_nodes);
        assert_eq!(discovery.get_peer_count(), 0);
    }

    #[test]
    fn test_add_remove_peer() {
        let mut discovery = PeerDiscovery::new(vec![]);
        let addr: SocketAddr = "127.0.0.1:8333".parse().unwrap();
        
        discovery.add_peer(addr);
        assert_eq!(discovery.get_peer_count(), 1);
        
        discovery.remove_peer(&addr);
        assert_eq!(discovery.get_peer_count(), 0);
    }

    #[test]
    fn test_get_random_peers() {
        let mut discovery = PeerDiscovery::new(vec![]);
        
        for i in 0..10 {
            let addr: SocketAddr = format!("127.0.0.1:{}", 8333 + i).parse().unwrap();
            discovery.add_peer(addr);
        }
        
        let random_peers = discovery.get_random_peers(5);
        assert_eq!(random_peers.len(), 5);
    }

    #[test]
    fn test_dns_seeder_creation() {
        let seeder = DNSSeeder::new();
        assert!(!seeder.dns_seeds.is_empty());
    }
}