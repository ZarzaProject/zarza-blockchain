use serde::{Deserialize, Serialize};
use std::fs;
use anyhow::Result;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub network: NetworkConfig,
    pub mining: MiningConfig,
    pub storage: StorageConfig,
    pub rpc: RpcConfig,
    pub consensus: ConsensusConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkConfig {
    pub listen_addr: String,
    pub port: u16,
    pub max_peers: usize,
    pub bootstrap_nodes: Vec<String>,
    pub protocol_version: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MiningConfig {
    pub enabled: bool,
    pub threads: usize,
    pub target_block_time: u64, // seconds
    pub difficulty_adjustment_interval: u64, // blocks
    pub max_block_size: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageConfig {
    pub data_dir: String,
    pub cache_size: usize,
    pub max_open_files: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcConfig {
    pub enabled: bool,
    pub listen_addr: String,
    pub port: u16,
    pub allowed_origins: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsensusConfig {
    pub initial_difficulty: u64,
    pub block_reward: u64,
    pub halving_interval: u64, // blocks
    pub max_supply: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            network: NetworkConfig {
                listen_addr: "0.0.0.0".to_string(),
                port: 8333,
                max_peers: 50,
                bootstrap_nodes: vec![],
                protocol_version: 1,
            },
            mining: MiningConfig {
                enabled: false,
                threads: num_cpus::get(),
                target_block_time: 60, // 1 minute
                difficulty_adjustment_interval: 2016,
                max_block_size: 1_000_000, // 1MB
            },
            storage: StorageConfig {
                data_dir: "./data".to_string(),
                cache_size: 100_000_000, // 100MB
                max_open_files: 1000,
            },
            rpc: RpcConfig {
                enabled: true,
                listen_addr: "127.0.0.1".to_string(),
                port: 8334,
                allowed_origins: vec!["*".to_string()],
            },
            consensus: ConsensusConfig {
                initial_difficulty: 1000,
                block_reward: 50_000_000, // 50 ZARZA (with 6 decimal places)
                halving_interval: 210_000,
                max_supply: 21_000_000_000_000, // 21M ZARZA
            },
        }
    }
}

impl Config {
    pub fn load(path: &str) -> Result<Self> {
        if !std::path::Path::new(path).exists() {
            let default_config = Self::default();
            let toml_string = toml::to_string_pretty(&default_config)?;
            fs::write(path, toml_string)?;
            return Ok(default_config);
        }

        let content = fs::read_to_string(path)?;
        let config: Config = toml::from_str(&content)?;
        Ok(config)
    }

    pub fn save(&self, path: &str) -> Result<()> {
        let toml_string = toml::to_string_pretty(self)?;
        fs::write(path, toml_string)?;
        Ok(())
    }
}