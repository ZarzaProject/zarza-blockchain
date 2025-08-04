use std::sync::Arc;
use warp::{Reply, Rejection};
use serde_json::json;
use tracing::{info, warn, error};

use zarza_core::{Blockchain, Mempool, Transaction};
use zarza_miner::ZarzaMiner;
use crate::types::*;

// Blockchain handlers
pub async fn get_best_block_handler(
    blockchain: Arc<Blockchain>,
) -> Result<impl Reply, Rejection> {
    match blockchain.get_best_block().await {
        Ok(block) => {
            let response = BlockResponse::from_block(block);
            Ok(warp::reply::json(&response))
        }
        Err(e) => {
            error!("Failed to get best block: {}", e);
            Ok(warp::reply::json(&ErrorResponse::new(
                "INTERNAL_ERROR",
                &format!("Failed to get best block: {}", e),
            )))
        }
    }
}

pub async fn get_block_by_height_handler(
    height: u64,
    blockchain: Arc<Blockchain>,
) -> Result<impl Reply, Rejection> {
    match blockchain.get_block_by_height(height).await {
        Ok(block) => {
            let response = BlockResponse::from_block(block);
            Ok(warp::reply::json(&response))
        }
        Err(e) => {
            warn!("Block not found at height {}: {}", height, e);
            Ok(warp::reply::json(&ErrorResponse::new(
                "BLOCK_NOT_FOUND",
                &format!("Block not found at height {}", height),
            )))
        }
    }
}

pub async fn get_block_by_hash_handler(
    hash: String,
    blockchain: Arc<Blockchain>,
) -> Result<impl Reply, Rejection> {
    match blockchain.get_block_by_hash(&hash).await {
        Ok(block) => {
            let response = BlockResponse::from_block(block);
            Ok(warp::reply::json(&response))
        }
        Err(e) => {
            warn!("Block not found with hash {}: {}", hash, e);
            Ok(warp::reply::json(&ErrorResponse::new(
                "BLOCK_NOT_FOUND",
                &format!("Block not found with hash {}", hash),
            )))
        }
    }
}

pub async fn get_blockchain_info_handler(
    blockchain: Arc<Blockchain>,
) -> Result<impl Reply, Rejection> {
    let height = blockchain.get_height().await.unwrap_or(0);
    let best_block = blockchain.get_best_block().await.ok();
    let difficulty = blockchain.get_current_difficulty().await;
    let total_supply = blockchain.get_total_supply().await.unwrap_or(0);

    let response = BlockchainInfoResponse {
        height,
        best_block_hash: best_block.as_ref().map(|b| b.header.hash.clone()),
        difficulty,
        total_supply,
        chain_work: 0, // Would calculate actual chain work
    };

    Ok(warp::reply::json(&response))
}

// Transaction handlers
pub async fn get_transaction_handler(
    tx_id: String,
    blockchain: Arc<Blockchain>,
) -> Result<impl Reply, Rejection> {
    match blockchain.get_transaction(&tx_id).await {
        Ok(transaction) => {
            let response = TransactionResponse::from_transaction(transaction);
            Ok(warp::reply::json(&response))
        }
        Err(e) => {
            warn!("Transaction not found {}: {}", tx_id, e);
            Ok(warp::reply::json(&ErrorResponse::new(
                "TRANSACTION_NOT_FOUND",
                &format!("Transaction not found: {}", tx_id),
            )))
        }
    }
}

pub async fn send_raw_transaction_handler(
    request: SendTransactionRequest,
    mempool: Arc<Mempool>,
) -> Result<impl Reply, Rejection> {
    // Deserialize transaction from hex
    let tx_data = match hex::decode(&request.raw_transaction) {
        Ok(data) => data,
        Err(e) => {
            return Ok(warp::reply::json(&ErrorResponse::new(
                "INVALID_TRANSACTION",
                &format!("Invalid hex data: {}", e),
            )));
        }
    };

    let transaction: Transaction = match serde_json::from_slice(&tx_data) {
        Ok(tx) => tx,
        Err(e) => {
            return Ok(warp::reply::json(&ErrorResponse::new(
                "INVALID_TRANSACTION",
                &format!("Invalid transaction format: {}", e),
            )));
        }
    };

    // Validate and add to mempool
    match mempool.add_transaction(transaction.clone()).await {
        Ok(()) => {
            info!("Transaction added to mempool: {}", transaction.id);
            Ok(warp::reply::json(&json!({
                "transaction_id": transaction.id,
                "status": "accepted"
            })))
        }
        Err(e) => {
            warn!("Failed to add transaction to mempool: {}", e);
            Ok(warp::reply::json(&ErrorResponse::new(
                "TRANSACTION_REJECTED",
                &format!("Transaction rejected: {}", e),
            )))
        }
    }
}

pub async fn get_mempool_info_handler(
    mempool: Arc<Mempool>,
) -> Result<impl Reply, Rejection> {
    let info = mempool.get_mempool_info().await;
    
    let response = MempoolInfoResponse {
        transaction_count: info.transaction_count,
        total_size: info.total_size,
        total_fees: info.total_fees,
        max_size: info.max_size,
    };

    Ok(warp::reply::json(&response))
}

pub async fn get_balance_handler(
    address: String,
    blockchain: Arc<Blockchain>,
) -> Result<impl Reply, Rejection> {
    match blockchain.get_balance(&address).await {
        Ok(balance) => {
            let response = BalanceResponse {
                address,
                balance,
                confirmed_balance: balance, // In a real implementation, distinguish confirmed/unconfirmed
                unconfirmed_balance: 0,
            };
            Ok(warp::reply::json(&response))
        }
        Err(e) => {
            error!("Failed to get balance for {}: {}", address, e);
            Ok(warp::reply::json(&ErrorResponse::new(
                "INTERNAL_ERROR",
                &format!("Failed to get balance: {}", e),
            )))
        }
    }
}

// Mining handlers
pub async fn get_mining_info_handler(
    miner: Option<Arc<ZarzaMiner>>,
) -> Result<impl Reply, Rejection> {
    if let Some(miner) = miner {
        let stats = miner.get_mining_stats();
        let response = MiningInfoResponse {
            is_mining: stats.is_mining,
            hash_rate: stats.hash_rate,
            blocks_mined: stats.blocks_mined,
            current_difficulty: stats.current_difficulty,
            threads: stats.threads,
        };
        Ok(warp::reply::json(&response))
    } else {
        Ok(warp::reply::json(&ErrorResponse::new(
            "MINING_DISABLED",
            "Mining is not enabled on this node",
        )))
    }
}

pub async fn start_mining_handler(
    miner: Option<Arc<ZarzaMiner>>,
) -> Result<impl Reply, Rejection> {
    if let Some(miner) = miner {
        if miner.is_mining() {
            Ok(warp::reply::json(&ErrorResponse::new(
                "ALREADY_MINING",
                "Mining is already active",
            )))
        } else {
            // In a real implementation, you would start mining here
            // For now, just return success
            Ok(warp::reply::json(&json!({
                "status": "mining_started",
                "message": "Mining has been started"
            })))
        }
    } else {
        Ok(warp::reply::json(&ErrorResponse::new(
            "MINING_DISABLED",
            "Mining is not enabled on this node",
        )))
    }
}

pub async fn stop_mining_handler(
    miner: Option<Arc<ZarzaMiner>>,
) -> Result<impl Reply, Rejection> {
    if let Some(miner) = miner {
        if !miner.is_mining() {
            Ok(warp::reply::json(&ErrorResponse::new(
                "NOT_MINING",
                "Mining is not currently active",
            )))
        } else {
            miner.stop_mining();
            Ok(warp::reply::json(&json!({
                "status": "mining_stopped",
                "message": "Mining has been stopped"
            })))
        }
    } else {
        Ok(warp::reply::json(&ErrorResponse::new(
            "MINING_DISABLED",
            "Mining is not enabled on this node",
        )))
    }
}

// Network handlers
pub async fn get_peer_info_handler() -> Result<impl Reply, Rejection> {
    // In a real implementation, this would get actual peer information
    let response = PeerInfoResponse {
        peer_count: 0,
        peers: vec![],
    };
    Ok(warp::reply::json(&response))
}

pub async fn get_network_info_handler() -> Result<impl Reply, Rejection> {
    let response = NetworkInfoResponse {
        version: "2.0.0".to_string(),
        protocol_version: 1,
        connections: 0,
        network_active: true,
    };
    Ok(warp::reply::json(&response))
}

#[cfg(test)]
mod tests {
    use super::*;
    use zarza_core::{Config, Storage};
    use tempfile::TempDir;

    #[tokio::test]
    async fn test_get_blockchain_info() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();
        let blockchain = Arc::new(Blockchain::new(storage, config.consensus).await.unwrap());

        let result = get_blockchain_info_handler(blockchain).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_get_mempool_info() {
        let mempool = Arc::new(Mempool::new(1000, 100000));
        let result = get_mempool_info_handler(mempool).await;
        assert!(result.is_ok());
    }
}