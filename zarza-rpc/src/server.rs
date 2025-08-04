use std::sync::Arc;
use std::net::SocketAddr;
use warp::Filter;
use tracing::{info, warn, error};

use zarza_core::{Blockchain, Mempool, Config};
use zarza_consensus::ConsensusEngine;
use zarza_miner::ZarzaMiner;
use zarza_core::error::{Result, ZarzaError};
use crate::handlers::*;
use crate::auth::AuthManager;

pub struct RpcServer {
    config: zarza_core::config::RpcConfig,
    blockchain: Arc<Blockchain>,
    consensus: Arc<ConsensusEngine>,
    mempool: Arc<Mempool>,
    miner: Option<Arc<ZarzaMiner>>,
    auth_manager: AuthManager,
}

impl RpcServer {
    pub fn new(
        config: zarza_core::config::RpcConfig,
        blockchain: Arc<Blockchain>,
        consensus: Arc<ConsensusEngine>,
        mempool: Arc<Mempool>,
        miner: Option<Arc<ZarzaMiner>>,
    ) -> Self {
        let auth_manager = AuthManager::new();
        
        Self {
            config,
            blockchain,
            consensus,
            mempool,
            miner,
            auth_manager,
        }
    }

    pub async fn start(&self) -> Result<()> {
        let addr: SocketAddr = format!("{}:{}", self.config.listen_addr, self.config.port)
            .parse()
            .map_err(|e| ZarzaError::NetworkError(format!("Invalid RPC address: {}", e)))?;

        info!("Starting RPC server on {}", addr);

        // Create shared state
        let blockchain = Arc::clone(&self.blockchain);
        let consensus = Arc::clone(&self.consensus);
        let mempool = Arc::clone(&self.mempool);
        let miner = self.miner.clone();

        // CORS configuration
        let cors = warp::cors()
            .allow_any_origin()
            .allow_headers(vec!["content-type", "authorization"])
            .allow_methods(vec!["GET", "POST", "OPTIONS"]);

        // Health check endpoint
        let health = warp::path("health")
            .and(warp::get())
            .map(|| {
                warp::reply::json(&serde_json::json!({
                    "status": "ok",
                    "timestamp": chrono::Utc::now().timestamp()
                }))
            });

        // Blockchain endpoints
        let blockchain_routes = self.create_blockchain_routes(Arc::clone(&blockchain));
        
        // Transaction endpoints
        let transaction_routes = self.create_transaction_routes(
            Arc::clone(&blockchain),
            Arc::clone(&mempool),
        );
        
        // Mining endpoints
        let mining_routes = self.create_mining_routes(miner.clone());
        
        // Network endpoints
        let network_routes = self.create_network_routes();

        // Combine all routes
        let routes = health
            .or(blockchain_routes)
            .or(transaction_routes)
            .or(mining_routes)
            .or(network_routes)
            .with(cors)
            .with(warp::log("zarza_rpc"));

        // Start server
        warp::serve(routes)
            .run(addr)
            .await;

        Ok(())
    }

    fn create_blockchain_routes(
        &self,
        blockchain: Arc<Blockchain>,
    ) -> impl Filter<Extract = impl warp::Reply, Error = warp::Rejection> + Clone {
        let get_best_block = warp::path!("api" / "v1" / "blockchain" / "best")
            .and(warp::get())
            .and(with_blockchain(Arc::clone(&blockchain)))
            .and_then(get_best_block_handler);

        let get_block_by_height = warp::path!("api" / "v1" / "blockchain" / "block" / u64)
            .and(warp::get())
            .and(with_blockchain(Arc::clone(&blockchain)))
            .and_then(get_block_by_height_handler);

        let get_block_by_hash = warp::path!("api" / "v1" / "blockchain" / "block" / String)
            .and(warp::get())
            .and(with_blockchain(Arc::clone(&blockchain)))
            .and_then(get_block_by_hash_handler);

        let get_blockchain_info = warp::path!("api" / "v1" / "blockchain" / "info")
            .and(warp::get())
            .and(with_blockchain(Arc::clone(&blockchain)))
            .and_then(get_blockchain_info_handler);

        get_best_block
            .or(get_block_by_height)
            .or(get_block_by_hash)
            .or(get_blockchain_info)
    }

    fn create_transaction_routes(
        &self,
        blockchain: Arc<Blockchain>,
        mempool: Arc<Mempool>,
    ) -> impl Filter<Extract = impl warp::Reply, Error = warp::Rejection> + Clone {
        let get_transaction = warp::path!("api" / "v1" / "transaction" / String)
            .and(warp::get())
            .and(with_blockchain(Arc::clone(&blockchain)))
            .and_then(get_transaction_handler);

        let send_raw_transaction = warp::path!("api" / "v1" / "transaction" / "send")
            .and(warp::post())
            .and(warp::body::json())
            .and(with_mempool(Arc::clone(&mempool)))
            .and_then(send_raw_transaction_handler);

        let get_mempool_info = warp::path!("api" / "v1" / "mempool" / "info")
            .and(warp::get())
            .and(with_mempool(Arc::clone(&mempool)))
            .and_then(get_mempool_info_handler);

        let get_balance = warp::path!("api" / "v1" / "address" / String / "balance")
            .and(warp::get())
            .and(with_blockchain(Arc::clone(&blockchain)))
            .and_then(get_balance_handler);

        get_transaction
            .or(send_raw_transaction)
            .or(get_mempool_info)
            .or(get_balance)
    }

    fn create_mining_routes(
        &self,
        miner: Option<Arc<ZarzaMiner>>,
    ) -> impl Filter<Extract = impl warp::Reply, Error = warp::Rejection> + Clone {
        let get_mining_info = warp::path!("api" / "v1" / "mining" / "info")
            .and(warp::get())
            .and(with_miner(miner.clone()))
            .and_then(get_mining_info_handler);

        let start_mining = warp::path!("api" / "v1" / "mining" / "start")
            .and(warp::post())
            .and(with_miner(miner.clone()))
            .and_then(start_mining_handler);

        let stop_mining = warp::path!("api" / "v1" / "mining" / "stop")
            .and(warp::post())
            .and(with_miner(miner))
            .and_then(stop_mining_handler);

        get_mining_info
            .or(start_mining)
            .or(stop_mining)
    }

    fn create_network_routes(
        &self,
    ) -> impl Filter<Extract = impl warp::Reply, Error = warp::Rejection> + Clone {
        let get_peer_info = warp::path!("api" / "v1" / "network" / "peers")
            .and(warp::get())
            .and_then(get_peer_info_handler);

        let get_network_info = warp::path!("api" / "v1" / "network" / "info")
            .and(warp::get())
            .and_then(get_network_info_handler);

        get_peer_info.or(get_network_info)
    }
}

// Helper functions to inject dependencies
fn with_blockchain(
    blockchain: Arc<Blockchain>,
) -> impl Filter<Extract = (Arc<Blockchain>,), Error = std::convert::Infallible> + Clone {
    warp::any().map(move || Arc::clone(&blockchain))
}

fn with_mempool(
    mempool: Arc<Mempool>,
) -> impl Filter<Extract = (Arc<Mempool>,), Error = std::convert::Infallible> + Clone {
    warp::any().map(move || Arc::clone(&mempool))
}

fn with_miner(
    miner: Option<Arc<ZarzaMiner>>,
) -> impl Filter<Extract = (Option<Arc<ZarzaMiner>>,), Error = std::convert::Infallible> + Clone {
    warp::any().map(move || miner.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zarza_core::{Config, Storage};
    use tempfile::TempDir;

    #[tokio::test]
    async fn test_rpc_server_creation() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();
        let blockchain = Arc::new(Blockchain::new(storage, config.consensus.clone()).await.unwrap());
        let consensus = Arc::new(ConsensusEngine::new(Arc::clone(&blockchain), config.consensus));
        let mempool = Arc::new(Mempool::new(1000, 100000));

        let rpc_server = RpcServer::new(
            config.rpc,
            blockchain,
            consensus,
            mempool,
            None,
        );

        // Just test that we can create the server
        assert_eq!(rpc_server.config.port, 8334);
    }
}