//! # Red P2P de Zarza v2.0 - Arquitectura de Alto Rendimiento
// ... (comentarios y código hasta `get_locator_hashes` iguales)

use std::collections::{HashMap, HashSet};
use std::error::Error as StdError;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use log::{error, info, debug, warn};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, broadcast, Mutex};
use tokio_util::codec::{Framed, LengthDelimitedCodec};

use zarza_consensus::blockchain::{Blockchain, BlockchainError};
use zarza_consensus::block::Block;
use crate::messages::{NetworkMessage, InvVect, InvType};

const _PEER_CONNECTION_TIMEOUT: Duration = Duration::from_secs(30);
const _MAX_CONCURRENT_DOWNLOADS: usize = 4;
const _MAX_HEADERS_PER_REQUEST: u64 = 2000;
const SYNC_CHECK_INTERVAL: Duration = Duration::from_secs(15);

#[derive(Clone, PartialEq, Debug)]
pub enum NodeStatus { Starting, SynchronizingHeaders, SynchronizingBlocks, Synced }
#[derive(Debug)]
enum P2PInternalMessage {
    PeerConnected(SocketAddr, mpsc::Sender<NetworkMessage>),
    PeerDisconnected(SocketAddr),
    NewBlockFromPeer(Box<Block>, SocketAddr),
}
pub struct P2PNode {
    address: SocketAddr,
    blockchain: Arc<Mutex<Blockchain>>,
    peers: Arc<Mutex<HashMap<SocketAddr, PeerInfo>>>,
    known_peers: Arc<Mutex<HashSet<SocketAddr>>>,
    status: Arc<Mutex<NodeStatus>>,
    internal_tx: mpsc::Sender<P2PInternalMessage>,
    internal_rx: Arc<Mutex<mpsc::Receiver<P2PInternalMessage>>>,
    broadcast_tx: broadcast::Sender<NetworkMessage>,
}
#[derive(Debug, Clone)]
pub struct PeerInfo { pub height: u64, pub version: String }

impl P2PNode {
    pub async fn new(settings: &config::Config, blockchain: Arc<Mutex<Blockchain>>) -> Result<Self, Box<dyn StdError + Send + Sync>> {
        let address: SocketAddr = format!("0.0.0.0:{}", settings.get::<u16>("network.port")?).parse()?;
        let (broadcast_tx, _) = broadcast::channel(256);
        let (internal_tx, internal_rx) = mpsc::channel(128);
        let seed_peers: HashSet<SocketAddr> = settings.get::<Vec<String>>("network.seed_peers").unwrap_or_default().into_iter().filter_map(|s| s.parse().ok()).collect();
        Ok(P2PNode { address, blockchain, peers: Arc::new(Mutex::new(HashMap::new())), known_peers: Arc::new(Mutex::new(seed_peers)), status: Arc::new(Mutex::new(NodeStatus::Starting)), internal_tx, internal_rx: Arc::new(Mutex::new(internal_rx)), broadcast_tx })
    }
    
    pub async fn start(self: Arc<Self>) -> Result<(), Box<dyn StdError + Send + Sync>> {
        info!("Iniciando motor de red P2P en {}", self.address);
        let listener = TcpListener::bind(self.address).await?;
        let sync_manager = SyncManager::new(self.clone());
        tokio::spawn(async move { sync_manager.run().await; });
        let listener_self = self.clone();
        tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((socket, addr)) => {
                        info!("🔌 Nueva conexión entrante desde: {}", addr);
                        let node_clone = listener_self.clone();
                        tokio::spawn(async move {
                            if let Err(e) = node_clone.handle_new_peer(socket, addr).await { error!("Error al manejar la conexión de {}: {}", addr, e); }
                        });
                    }
                    Err(e) => error!("Error al aceptar conexión: {}", e),
                }
            }
        });
        self.clone().connect_to_initial_peers().await;
        self.main_loop().await
    }
    
    async fn main_loop(&self) -> Result<(), Box<dyn StdError + Send + Sync>> {
        let mut rx = self.internal_rx.lock().await;
        loop {
            if let Some(msg) = rx.recv().await {
                match msg {
                    P2PInternalMessage::PeerConnected(addr, _peer_tx) => { info!("[P2P Actor] Peer {} conectado.", addr); self.known_peers.lock().await.insert(addr); }
                    P2PInternalMessage::PeerDisconnected(addr) => { warn!("[P2P Actor] Peer {} desconectado.", addr); self.peers.lock().await.remove(&addr); }
                    P2PInternalMessage::NewBlockFromPeer(block, _from_addr) => {
                         debug!("[P2P Actor] Recibido bloque #{} para posible procesamiento.", block.header.index);
                         let mut bc = self.blockchain.lock().await;
                         match bc.add_block(*block) {
                            Ok(_) => {
                                let new_block = bc.get_last_block().unwrap();
                                let inv_vect = InvVect { object_type: InvType::Block, hash: new_block.header.hash.clone() };
                                let inv_msg = NetworkMessage::Inv(vec![inv_vect]);
                                if self.broadcast_tx.send(inv_msg).is_err() { warn!("No hay peers para anunciar el nuevo bloque."); }
                            }
                            Err(BlockchainError::InvalidBlock(reason)) => { warn!("Bloque recibido de un peer es inválido: {}", reason); }
                            Err(e) => { error!("Error inesperado al procesar bloque de un peer: {}", e); }
                         }
                    }
                }
            }
        }
    }
    
    async fn connect_to_initial_peers(self: Arc<Self>) {
        let seeds: Vec<SocketAddr> = self.known_peers.lock().await.iter().cloned().collect();
        for peer_addr in seeds {
            if peer_addr != self.address {
                let self_clone = self.clone();
                tokio::spawn(async move {
                    info!("Intentando conectar al seed peer: {}", peer_addr);
                    if let Ok(socket) = TcpStream::connect(peer_addr).await {
                       if let Err(e) = self_clone.handle_new_peer(socket, peer_addr).await { error!("Error en la conexión con el seed peer {}: {}", peer_addr, e); }
                    } else { warn!("No se pudo conectar al seed peer {}", peer_addr); }
                });
            }
        }
    }

    async fn handle_new_peer(&self, socket: TcpStream, addr: SocketAddr) -> Result<(), Box<dyn StdError + Send + Sync>> {
        let (peer_tx, peer_rx) = mpsc::channel(128);
        self.internal_tx.send(P2PInternalMessage::PeerConnected(addr, peer_tx.clone())).await?;
        let connection_handler = PeerConnection { addr, framed: Framed::new(socket, LengthDelimitedCodec::new()), internal_tx: self.internal_tx.clone(), peer_rx, broadcast_rx: self.broadcast_tx.subscribe() };
        connection_handler.run().await
    }
    
    pub fn get_broadcast_sender(&self) -> broadcast::Sender<NetworkMessage> { self.broadcast_tx.clone() }
}

struct PeerConnection { addr: SocketAddr, framed: Framed<TcpStream, LengthDelimitedCodec>, internal_tx: mpsc::Sender<P2PInternalMessage>, peer_rx: mpsc::Receiver<NetworkMessage>, broadcast_rx: broadcast::Receiver<NetworkMessage> }
impl PeerConnection {
    async fn run(mut self) -> Result<(), Box<dyn StdError + Send + Sync>> {
        self.framed.send(serde_json::to_string(&NetworkMessage::GetHeight)?.into()).await?;
        loop {
            tokio::select! {
                frame = self.framed.next() => {
                    match frame {
                        Some(Ok(bytes)) => { if let Ok(msg) = serde_json::from_slice::<NetworkMessage>(&bytes) { self.handle_message_from_peer(msg).await?; } }
                        Some(Err(e)) => { error!("Error al leer del socket de {}: {}", self.addr, e); break; }
                        None => { info!("Conexión con {} cerrada por el peer.", self.addr); break; }
                    }
                },
                Some(msg) = self.peer_rx.recv() => { self.framed.send(serde_json::to_string(&msg)?.into()).await?; },
                Ok(msg) = self.broadcast_rx.recv() => { self.framed.send(serde_json::to_string(&msg)?.into()).await?; }
            }
        }
        self.internal_tx.send(P2PInternalMessage::PeerDisconnected(self.addr)).await?;
        Ok(())
    }

    async fn handle_message_from_peer(&self, msg: NetworkMessage) -> Result<(), Box<dyn StdError + Send + Sync>> {
        debug!("Mensaje recibido de {}: {:?}", self.addr, msg);
        match msg {
            NetworkMessage::Block(block) => { self.internal_tx.send(P2PInternalMessage::NewBlockFromPeer(block, self.addr)).await?; }
            _ => { /* ... */ }
        }
        Ok(())
    }
}

struct SyncManager { node: Arc<P2PNode> }
impl SyncManager {
    fn new(node: Arc<P2PNode>) -> Self { Self { node } }
    async fn run(&self) {
        info!("✅ Sync Manager iniciado.");
        loop {
            tokio::time::sleep(SYNC_CHECK_INTERVAL).await;
            let status = self.node.status.lock().await.clone();
            if status == NodeStatus::Synced { continue; }
            info!("🔄 Comprobando estado de sincronización...");
            let best_peer = self.find_best_sync_peer().await;
            if best_peer.is_none() { warn!("No hay peers disponibles para sincronizar. Esperando..."); continue; }
            let (peer_addr, peer_info) = best_peer.unwrap();
            let our_height = match self.node.blockchain.lock().await.get_last_block() {
                Ok(block) => block.header.index,
                Err(_) => 0,
            };
            if peer_info.height <= our_height { info!("Estamos al día con la red (altura {}). Sincronización completada.", our_height); *self.node.status.lock().await = NodeStatus::Synced; continue; }
            info!("Sincronización necesaria. Altura local: {}, Red: {}. Sincronizando desde {}", our_height, peer_info.height, peer_addr);
            if let Err(e) = self.synchronize_with_peer(peer_addr).await { error!("Error durante la sincronización con {}: {}. Probando otro peer la próxima vez.", peer_addr, e); }
        }
    }
    
    async fn find_best_sync_peer(&self) -> Option<(SocketAddr, PeerInfo)> {
        let peers = self.node.peers.lock().await;
        peers.iter().max_by_key(|(_, info)| info.height).map(|(addr, info)| (*addr, info.clone()))
    }
    
    async fn synchronize_with_peer(&self, _peer_addr: SocketAddr) -> Result<(), String> {
        *self.node.status.lock().await = NodeStatus::SynchronizingHeaders;
        let _locator_hashes = self.get_locator_hashes().await;
        info!("Iniciando sincronización de cabeceras (lógica placeholder)...");
        *self.node.status.lock().await = NodeStatus::Synced;
        info!("Sincronización (placeholder) completada.");
        Ok(())
    }
    
    async fn get_locator_hashes(&self) -> Vec<String> {
        let bc = self.node.blockchain.lock().await;
        let mut hashes = Vec::new();
        let mut current_hash = bc.tip.clone();

        for _ in 0..10 {
            // --- CORRECCIÓN FINAL ---
            // Usamos el nuevo método público `get_block_by_hash`
            if let Ok(Some(block)) = bc.get_block_by_hash(&current_hash) {
                hashes.push(block.header.hash.clone());
                if block.header.index == 0 { break; }
                current_hash = block.header.previous_hash;
            } else {
                break;
            }
        }
        // --- FIN DE LA CORRECCIÓN ---
        hashes
    }
}