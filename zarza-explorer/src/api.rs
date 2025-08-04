use std::sync::Arc;
use std::collections::HashMap;
use warp::{Reply, Rejection};
use serde_json::json;
use tracing::{info, warn, error};

use zarza_core::{Blockchain, Mempool};
use crate::templates::*;

pub async fn api_stats_handler(
    blockchain: Arc<Blockchain>,
    mempool: Arc<Mempool>,
) -> Result<impl Reply, Rejection> {
    let height = blockchain.get_height().await.unwrap_or(0);
    let difficulty = blockchain.get_current_difficulty().await;
    let total_supply = blockchain.get_total_supply().await.unwrap_or(0);
    let mempool_info = mempool.get_mempool_info().await;

    let stats = json!({
        "height": height,
        "difficulty": difficulty,
        "total_supply": total_supply,
        "mempool_transactions": mempool_info.transaction_count,
        "mempool_size": mempool_info.total_size,
        "mempool_fees": mempool_info.total_fees,
        "formatted_supply": format_zarza(total_supply),
        "formatted_difficulty": format_difficulty(difficulty),
        "formatted_mempool_size": format_bytes(mempool_info.total_size)
    });

    Ok(warp::reply::json(&stats))
}

pub async fn api_recent_blocks_handler(
    params: HashMap<String, String>,
    blockchain: Arc<Blockchain>,
) -> Result<impl Reply, Rejection> {
    let limit: usize = params.get("limit")
        .and_then(|l| l.parse().ok())
        .unwrap_or(10)
        .min(50); // Max 50 blocks

    let current_height = blockchain.get_height().await.unwrap_or(0);
    let mut blocks = Vec::new();

    for i in 0..limit {
        if current_height >= i as u64 {
            let height = current_height - i as u64;
            if let Ok(block) = blockchain.get_block_by_height(height).await {
                let block_info = json!({
                    "hash": block.header.hash,
                    "height": block.header.height,
                    "timestamp": block.header.timestamp,
                    "transaction_count": block.transactions.len(),
                    "difficulty": block.header.difficulty,
                    "size": serde_json::to_string(&block).unwrap_or_default().len(),
                    "formatted_timestamp": format_timestamp(block.header.timestamp),
                    "formatted_hash": format_hash(&block.header.hash, 16),
                    "formatted_difficulty": format_difficulty(block.header.difficulty)
                });
                blocks.push(block_info);
            }
        }
    }

    Ok(warp::reply::json(&json!({
        "blocks": blocks,
        "count": blocks.len()
    })))
}

pub async fn api_recent_transactions_handler(
    params: HashMap<String, String>,
    blockchain: Arc<Blockchain>,
) -> Result<impl Reply, Rejection> {
    let limit: usize = params.get("limit")
        .and_then(|l| l.parse().ok())
        .unwrap_or(10)
        .min(100); // Max 100 transactions

    let current_height = blockchain.get_height().await.unwrap_or(0);
    let mut transactions = Vec::new();

    // Get transactions from recent blocks
    for i in 0..20 { // Check last 20 blocks
        if current_height >= i as u64 && transactions.len() < limit {
            let height = current_height - i as u64;
            if let Ok(block) = blockchain.get_block_by_height(height).await {
                for tx in block.transactions {
                    if transactions.len() < limit {
                        let tx_info = json!({
                            "id": tx.id,
                            "input_count": tx.inputs.len(),
                            "output_count": tx.outputs.len(),
                            "fee": tx.fee,
                            "timestamp": tx.timestamp,
                            "block_height": height,
                            "size": serde_json::to_string(&tx).unwrap_or_default().len(),
                            "formatted_id": format_hash(&tx.id, 16),
                            "formatted_fee": format_zarza(tx.fee),
                            "formatted_timestamp": format_timestamp(tx.timestamp)
                        });
                        transactions.push(tx_info);
                    }
                }
            }
        }
    }

    Ok(warp::reply::json(&json!({
        "transactions": transactions,
        "count": transactions.len()
    })))
}

pub async fn api_search_handler(
    query: String,
    blockchain: Arc<Blockchain>,
) -> Result<impl Reply, Rejection> {
    let mut results = Vec::new();

    // Try to search as block height
    if let Ok(height) = query.parse::<u64>() {
        if let Ok(block) = blockchain.get_block_by_height(height).await {
            results.push(json!({
                "type": "block",
                "identifier": block.header.hash,
                "description": format!("Block #{}", height),
                "url": format!("/block/{}", height),
                "data": {
                    "height": height,
                    "hash": block.header.hash,
                    "timestamp": block.header.timestamp,
                    "transaction_count": block.transactions.len()
                }
            }));
        }
    }

    // Try to search as block hash
    if query.len() == 64 && query.chars().all(|c| c.is_ascii_hexdigit()) {
        if let Ok(block) = blockchain.get_block_by_hash(&query).await {
            results.push(json!({
                "type": "block",
                "identifier": query,
                "description": format!("Block #{}", block.header.height),
                "url": format!("/block/{}", query),
                "data": {
                    "height": block.header.height,
                    "hash": block.header.hash,
                    "timestamp": block.header.timestamp,
                    "transaction_count": block.transactions.len()
                }
            }));
        }
    }

    // Try to search as transaction ID
    if query.len() == 64 && query.chars().all(|c| c.is_ascii_hexdigit()) {
        if let Ok(transaction) = blockchain.get_transaction(&query).await {
            results.push(json!({
                "type": "transaction",
                "identifier": query,
                "description": "Transaction",
                "url": format!("/tx/{}", query),
                "data": {
                    "id": transaction.id,
                    "input_count": transaction.inputs.len(),
                    "output_count": transaction.outputs.len(),
                    "fee": transaction.fee,
                    "timestamp": transaction.timestamp
                }
            }));
        }
    }

    // Try to search as address
    if query.starts_with("zarza1") && query.len() > 10 {
        let balance = blockchain.get_balance(&query).await.unwrap_or(0);
        results.push(json!({
            "type": "address",
            "identifier": query,
            "description": format!("Balance: {}", format_zarza(balance)),
            "url": format!("/address/{}", query),
            "data": {
                "address": query,
                "balance": balance,
                "formatted_balance": format_zarza(balance)
            }
        }));
    }

    Ok(warp::reply::json(&json!({
        "query": query,
        "results": results,
        "count": results.len()
    })))
}

pub async fn api_block_handler(
    block_identifier: String,
    blockchain: Arc<Blockchain>,
) -> Result<impl Reply, Rejection> {
    let block = if block_identifier.chars().all(|c| c.is_ascii_digit()) {
        let height: u64 = block_identifier.parse().unwrap_or(0);
        blockchain.get_block_by_height(height).await
    } else {
        blockchain.get_block_by_hash(&block_identifier).await
    };

    match block {
        Ok(block) => {
            let transactions: Vec<_> = block.transactions.iter().map(|tx| {
                json!({
                    "id": tx.id,
                    "input_count": tx.inputs.len(),
                    "output_count": tx.outputs.len(),
                    "fee": tx.fee,
                    "formatted_id": format_hash(&tx.id, 16),
                    "formatted_fee": format_zarza(tx.fee)
                })
            }).collect();

            let block_data = json!({
                "hash": block.header.hash,
                "height": block.header.height,
                "timestamp": block.header.timestamp,
                "previous_hash": block.header.previous_hash,
                "merkle_root": block.header.merkle_root,
                "nonce": block.header.nonce,
                "difficulty": block.header.difficulty,
                "transaction_count": block.transactions.len(),
                "transactions": transactions,
                "size": serde_json::to_string(&block).unwrap_or_default().len(),
                "formatted_timestamp": format_timestamp(block.header.timestamp),
                "formatted_hash": format_hash(&block.header.hash, 16),
                "formatted_previous_hash": format_hash(&block.header.previous_hash, 16),
                "formatted_merkle_root": format_hash(&block.header.merkle_root, 16),
                "formatted_difficulty": format_difficulty(block.header.difficulty),
                "formatted_size": format_bytes(serde_json::to_string(&block).unwrap_or_default().len())
            });

            Ok(warp::reply::json(&block_data))
        }
        Err(e) => {
            warn!("Block not found: {}: {}", block_identifier, e);
            Ok(warp::reply::json(&json!({
                "error": "Block not found",
                "identifier": block_identifier
            })))
        }
    }
}

pub async fn api_transaction_handler(
    tx_id: String,
    blockchain: Arc<Blockchain>,
) -> Result<impl Reply, Rejection> {
    match blockchain.get_transaction(&tx_id).await {
        Ok(transaction) => {
            let inputs: Vec<_> = transaction.inputs.iter().map(|input| {
                json!({
                    "previous_tx_id": input.previous_tx_id,
                    "output_index": input.output_index,
                    "script_sig": input.script_sig,
                    "sequence": input.sequence,
                    "formatted_tx_id": format_hash(&input.previous_tx_id, 16)
                })
            }).collect();

            let outputs: Vec<_> = transaction.outputs.iter().enumerate().map(|(index, output)| {
                json!({
                    "index": index,
                    "amount": output.amount,
                    "recipient_address": output.recipient_address,
                    "script_pub_key": output.script_pub_key,
                    "formatted_amount": format_zarza(output.amount),
                    "formatted_address": format_hash(&output.recipient_address, 16)
                })
            }).collect();

            let tx_data = json!({
                "id": transaction.id,
                "inputs": inputs,
                "outputs": outputs,
                "fee": transaction.fee,
                "timestamp": transaction.timestamp,
                "size": serde_json::to_string(&transaction).unwrap_or_default().len(),
                "formatted_id": format_hash(&transaction.id, 16),
                "formatted_fee": format_zarza(transaction.fee),
                "formatted_timestamp": format_timestamp(transaction.timestamp),
                "formatted_size": format_bytes(serde_json::to_string(&transaction).unwrap_or_default().len())
            });

            Ok(warp::reply::json(&tx_data))
        }
        Err(e) => {
            warn!("Transaction not found: {}: {}", tx_id, e);
            Ok(warp::reply::json(&json!({
                "error": "Transaction not found",
                "tx_id": tx_id
            })))
        }
    }
}

pub async fn api_address_handler(
    address: String,
    blockchain: Arc<Blockchain>,
) -> Result<impl Reply, Rejection> {
    let balance = blockchain.get_balance(&address).await.unwrap_or(0);
    
    // In a real implementation, you would get transaction history for the address
    let transactions = Vec::<serde_json::Value>::new();

    let address_data = json!({
        "address": address,
        "balance": balance,
        "transaction_count": transactions.len(),
        "transactions": transactions,
        "formatted_balance": format_zarza(balance),
        "formatted_address": format_hash(&address, 16)
    });

    Ok(warp::reply::json(&address_data))
}

pub async fn api_mempool_handler(
    mempool: Arc<Mempool>,
) -> Result<impl Reply, Rejection> {
    let mempool_info = mempool.get_mempool_info().await;
    let transactions = mempool.get_all_transactions().await.unwrap_or_default();

    let tx_data: Vec<_> = transactions.iter().map(|tx| {
        json!({
            "id": tx.id,
            "input_count": tx.inputs.len(),
            "output_count": tx.outputs.len(),
            "fee": tx.fee,
            "timestamp": tx.timestamp,
            "size": serde_json::to_string(tx).unwrap_or_default().len(),
            "formatted_id": format_hash(&tx.id, 16),
            "formatted_fee": format_zarza(tx.fee),
            "formatted_timestamp": format_timestamp(tx.timestamp)
        })
    }).collect();

    let mempool_data = json!({
        "transaction_count": mempool_info.transaction_count,
        "total_size": mempool_info.total_size,
        "total_fees": mempool_info.total_fees,
        "max_size": mempool_info.max_size,
        "transactions": tx_data,
        "formatted_total_size": format_bytes(mempool_info.total_size),
        "formatted_total_fees": format_zarza(mempool_info.total_fees)
    });

    Ok(warp::reply::json(&mempool_data))
}

#[cfg(test)]
mod tests {
    use super::*;
    use zarza_core::{Config, Storage};
    use tempfile::TempDir;

    #[tokio::test]
    async fn test_api_stats_handler() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();
        let blockchain = Arc::new(Blockchain::new(storage, config.consensus).await.unwrap());
        let mempool = Arc::new(Mempool::new(1000, 100000));

        let result = api_stats_handler(blockchain, mempool).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_api_recent_blocks_handler() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();
        let blockchain = Arc::new(Blockchain::new(storage, config.consensus).await.unwrap());

        let params = HashMap::new();
        let result = api_recent_blocks_handler(params, blockchain).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_api_search_handler() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();
        let blockchain = Arc::new(Blockchain::new(storage, config.consensus).await.unwrap());

        let result = api_search_handler("0".to_string(), blockchain).await;
        assert!(result.is_ok());
    }
}