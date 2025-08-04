use serde::{Deserialize, Serialize};
use zarza_core::{Block, Transaction};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum NetworkMessage {
    // Handshake messages
    Version(VersionMessage),
    VersionAck,
    
    // Block messages
    GetBlocks(GetBlocksMessage),
    Blocks(Vec<Block>),
    NewBlock(Block),
    
    // Transaction messages
    NewTransaction(Transaction),
    GetMempool,
    MempoolTransactions(Vec<Transaction>),
    
    // Peer discovery
    GetPeers,
    Peers(Vec<String>),
    
    // Ping/Pong for keepalive
    Ping(u64),
    Pong(u64),
    
    // Error handling
    Error(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionMessage {
    pub version: u32,
    pub services: u64,
    pub timestamp: i64,
    pub addr_recv: String,
    pub addr_from: String,
    pub nonce: u64,
    pub user_agent: String,
    pub start_height: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetBlocksMessage {
    pub version: u32,
    pub block_locator_hashes: Vec<String>,
    pub hash_stop: String,
}

impl NetworkMessage {
    pub fn serialize(&self) -> Result<Vec<u8>, bincode::Error> {
        bincode::serialize(self)
    }

    pub fn deserialize(data: &[u8]) -> Result<Self, bincode::Error> {
        bincode::deserialize(data)
    }

    pub fn message_type(&self) -> &'static str {
        match self {
            NetworkMessage::Version(_) => "version",
            NetworkMessage::VersionAck => "verack",
            NetworkMessage::GetBlocks(_) => "getblocks",
            NetworkMessage::Blocks(_) => "blocks",
            NetworkMessage::NewBlock(_) => "newblock",
            NetworkMessage::NewTransaction(_) => "newtx",
            NetworkMessage::GetMempool => "getmempool",
            NetworkMessage::MempoolTransactions(_) => "mempooltxs",
            NetworkMessage::GetPeers => "getpeers",
            NetworkMessage::Peers(_) => "peers",
            NetworkMessage::Ping(_) => "ping",
            NetworkMessage::Pong(_) => "pong",
            NetworkMessage::Error(_) => "error",
        }
    }
}

impl VersionMessage {
    pub fn new(
        addr_recv: String,
        addr_from: String,
        start_height: u64,
    ) -> Self {
        Self {
            version: 1,
            services: 1, // NODE_NETWORK
            timestamp: chrono::Utc::now().timestamp(),
            addr_recv,
            addr_from,
            nonce: rand::random(),
            user_agent: "/Zarza:2.0.0/".to_string(),
            start_height,
        }
    }
}

impl GetBlocksMessage {
    pub fn new(block_locator_hashes: Vec<String>, hash_stop: String) -> Self {
        Self {
            version: 1,
            block_locator_hashes,
            hash_stop,
        }
    }
}