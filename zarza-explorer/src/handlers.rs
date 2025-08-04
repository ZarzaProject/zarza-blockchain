use std::sync::Arc;
use std::collections::HashMap;
use warp::{Reply, Rejection};
use askama::Template;
use tracing::{info, warn, error};

use zarza_core::{Blockchain, Mempool};
use crate::templates::*;

pub async fn home_handler(
    blockchain: Arc<Blockchain>,
    mempool: Arc<Mempool>,
) -> Result<impl Reply, Rejection> {
    let stats = match get_blockchain_stats(&blockchain, &mempool).await {
        Ok(stats) => stats,
        Err(e) => {
            error!("Failed to get blockchain stats: {}", e);
            return Ok(warp::reply::html("Error loading blockchain stats".to_string()));
        }
    };

    let recent_blocks = match get_recent_blocks(&blockchain, 10).await {
        Ok(blocks) => blocks,
        Err(e) => {
            warn!("Failed to get recent blocks: {}", e);
            vec![]
        }
    };

    let recent_transactions = match get_recent_transactions(&blockchain, 10).await {
        Ok(txs) => txs,
        Err(e) => {
            warn!("Failed to get recent transactions: {}", e);
            vec![]
        }
    };

    let template = HomeTemplate {
        stats,
        recent_blocks,
        recent_transactions,
    };

    match template.render() {
        Ok(html) => Ok(warp::reply::html(html)),
        Err(e) => {
            error!("Template rendering error: {}", e);
            Ok(warp::reply::html("Template rendering error".to_string()))
        }
    }
}

pub async fn block_page_handler(
    block_identifier: String,
    blockchain: Arc<Blockchain>,
) -> Result<impl Reply, Rejection> {
    let block = if block_identifier.chars().all(|c| c.is_ascii_digit()) {
        // It's a height
        let height: u64 = block_identifier.parse().unwrap_or(0);
        blockchain.get_block_by_height(height).await
    } else {
        // It's a hash
        blockchain.get_block_by_hash(&block_identifier).await
    };

    match block {
        Ok(block) => {
            let block_info = BlockInfo::from_block(block);
            let template = BlockTemplate { block: block_info };
            
            match template.render() {
                Ok(html) => Ok(warp::reply::html(html)),
                Err(e) => {
                    error!("Template rendering error: {}", e);
                    Ok(warp::reply::html("Template rendering error".to_string()))
                }
            }
        }
        Err(e) => {
            warn!("Block not found: {}: {}", block_identifier, e);
            let template = NotFoundTemplate {
                item_type: "Block".to_string(),
                identifier: block_identifier,
            };
            
            match template.render() {
                Ok(html) => Ok(warp::reply::html(html)),
                Err(_) => Ok(warp::reply::html("Block not found".to_string())),
            }
        }
    }
}

pub async fn transaction_page_handler(
    tx_id: String,
    blockchain: Arc<Blockchain>,
) -> Result<impl Reply, Rejection> {
    match blockchain.get_transaction(&tx_id).await {
        Ok(transaction) => {
            let tx_info = TransactionInfo::from_transaction(transaction);
            let template = TransactionTemplate { transaction: tx_info };
            
            match template.render() {
                Ok(html) => Ok(warp::reply::html(html)),
                Err(e) => {
                    error!("Template rendering error: {}", e);
                    Ok(warp::reply::html("Template rendering error".to_string()))
                }
            }
        }
        Err(e) => {
            warn!("Transaction not found: {}: {}", tx_id, e);
            let template = NotFoundTemplate {
                item_type: "Transaction".to_string(),
                identifier: tx_id,
            };
            
            match template.render() {
                Ok(html) => Ok(warp::reply::html(html)),
                Err(_) => Ok(warp::reply::html("Transaction not found".to_string())),
            }
        }
    }
}

pub async fn address_page_handler(
    address: String,
    blockchain: Arc<Blockchain>,
) -> Result<impl Reply, Rejection> {
    let balance = blockchain.get_balance(&address).await.unwrap_or(0);
    let transactions = get_address_transactions(&blockchain, &address, 50).await.unwrap_or_default();
    
    let address_info = AddressInfo {
        address: address.clone(),
        balance,
        transaction_count: transactions.len(),
        transactions,
    };

    let template = AddressTemplate { address: address_info };
    
    match template.render() {
        Ok(html) => Ok(warp::reply::html(html)),
        Err(e) => {
            error!("Template rendering error: {}", e);
            Ok(warp::reply::html("Template rendering error".to_string()))
        }
    }
}

pub async fn blocks_page_handler(
    params: HashMap<String, String>,
    blockchain: Arc<Blockchain>,
) -> Result<impl Reply, Rejection> {
    let page: usize = params.get("page")
        .and_then(|p| p.parse().ok())
        .unwrap_or(1);
    
    let per_page = 25;
    let offset = (page - 1) * per_page;

    let current_height = blockchain.get_height().await.unwrap_or(0);
    let total_pages = ((current_height as usize + per_page - 1) / per_page).max(1);

    let blocks = get_blocks_range(&blockchain, offset, per_page).await.unwrap_or_default();

    let template = BlocksTemplate {
        blocks,
        current_page: page,
        total_pages,
        has_prev: page > 1,
        has_next: page < total_pages,
        prev_page: if page > 1 { page - 1 } else { 1 },
        next_page: if page < total_pages { page + 1 } else { total_pages },
    };

    match template.render() {
        Ok(html) => Ok(warp::reply::html(html)),
        Err(e) => {
            error!("Template rendering error: {}", e);
            Ok(warp::reply::html("Template rendering error".to_string()))
        }
    }
}

pub async fn mempool_page_handler(
    mempool: Arc<Mempool>,
) -> Result<impl Reply, Rejection> {
    let mempool_info = mempool.get_mempool_info().await;
    let transactions = mempool.get_all_transactions().await.unwrap_or_default();
    
    let tx_infos: Vec<TransactionInfo> = transactions
        .into_iter()
        .map(TransactionInfo::from_transaction)
        .collect();

    let template = MempoolTemplate {
        transaction_count: mempool_info.transaction_count,
        total_size: mempool_info.total_size,
        total_fees: mempool_info.total_fees,
        transactions: tx_infos,
    };

    match template.render() {
        Ok(html) => Ok(warp::reply::html(html)),
        Err(e) => {
            error!("Template rendering error: {}", e);
            Ok(warp::reply::html("Template rendering error".to_string()))
        }
    }
}

pub async fn search_handler(
    params: HashMap<String, String>,
    blockchain: Arc<Blockchain>,
) -> Result<impl Reply, Rejection> {
    let query = params.get("q").cloned().unwrap_or_default();
    
    if query.is_empty() {
        let template = SearchTemplate {
            query: query.clone(),
            results: vec![],
            no_results: false,
        };
        
        return match template.render() {
            Ok(html) => Ok(warp::reply::html(html)),
            Err(_) => Ok(warp::reply::html("Search error".to_string())),
        };
    }

    let results = perform_search(&blockchain, &query).await;
    let no_results = results.is_empty();

    let template = SearchTemplate {
        query,
        results,
        no_results,
    };

    match template.render() {
        Ok(html) => Ok(warp::reply::html(html)),
        Err(e) => {
            error!("Template rendering error: {}", e);
            Ok(warp::reply::html("Template rendering error".to_string()))
        }
    }
}

// Helper functions
async fn get_blockchain_stats(
    blockchain: &Arc<Blockchain>,
    mempool: &Arc<Mempool>,
) -> Result<BlockchainStats, Box<dyn std::error::Error + Send + Sync>> {
    let height = blockchain.get_height().await?;
    let difficulty = blockchain.get_current_difficulty().await;
    let total_supply = blockchain.get_total_supply().await?;
    let mempool_info = mempool.get_mempool_info().await;

    Ok(BlockchainStats {
        height,
        difficulty,
        total_supply,
        mempool_transactions: mempool_info.transaction_count,
        mempool_size: mempool_info.total_size,
    })
}

async fn get_recent_blocks(
    blockchain: &Arc<Blockchain>,
    count: usize,
) -> Result<Vec<BlockInfo>, Box<dyn std::error::Error + Send + Sync>> {
    let current_height = blockchain.get_height().await?;
    let mut blocks = Vec::new();

    for i in 0..count {
        if current_height >= i as u64 {
            let height = current_height - i as u64;
            if let Ok(block) = blockchain.get_block_by_height(height).await {
                blocks.push(BlockInfo::from_block(block));
            }
        }
    }

    Ok(blocks)
}

async fn get_recent_transactions(
    blockchain: &Arc<Blockchain>,
    count: usize,
) -> Result<Vec<TransactionInfo>, Box<dyn std::error::Error + Send + Sync>> {
    let current_height = blockchain.get_height().await?;
    let mut transactions = Vec::new();

    // Get transactions from recent blocks
    for i in 0..10 { // Check last 10 blocks
        if current_height >= i as u64 && transactions.len() < count {
            let height = current_height - i as u64;
            if let Ok(block) = blockchain.get_block_by_height(height).await {
                for tx in block.transactions {
                    if transactions.len() < count {
                        transactions.push(TransactionInfo::from_transaction(tx));
                    }
                }
            }
        }
    }

    Ok(transactions)
}

async fn get_address_transactions(
    blockchain: &Arc<Blockchain>,
    address: &str,
    limit: usize,
) -> Result<Vec<TransactionInfo>, Box<dyn std::error::Error + Send + Sync>> {
    // In a real implementation, this would query an address index
    // For now, we'll return an empty list
    Ok(vec![])
}

async fn get_blocks_range(
    blockchain: &Arc<Blockchain>,
    offset: usize,
    limit: usize,
) -> Result<Vec<BlockInfo>, Box<dyn std::error::Error + Send + Sync>> {
    let current_height = blockchain.get_height().await?;
    let mut blocks = Vec::new();

    for i in 0..limit {
        let height_index = offset + i;
        if current_height >= height_index as u64 {
            let height = current_height - height_index as u64;
            if let Ok(block) = blockchain.get_block_by_height(height).await {
                blocks.push(BlockInfo::from_block(block));
            }
        }
    }

    Ok(blocks)
}

async fn perform_search(
    blockchain: &Arc<Blockchain>,
    query: &str,
) -> Vec<SearchResult> {
    let mut results = Vec::new();

    // Try to search as block height
    if let Ok(height) = query.parse::<u64>() {
        if let Ok(block) = blockchain.get_block_by_height(height).await {
            results.push(SearchResult {
                result_type: "Block".to_string(),
                identifier: block.header.hash.clone(),
                description: format!("Block #{}", height),
                url: format!("/block/{}", height),
            });
        }
    }

    // Try to search as block hash
    if query.len() == 64 { // Assuming 64-character hex hash
        if let Ok(block) = blockchain.get_block_by_hash(query).await {
            results.push(SearchResult {
                result_type: "Block".to_string(),
                identifier: query.to_string(),
                description: format!("Block #{}", block.header.height),
                url: format!("/block/{}", query),
            });
        }
    }

    // Try to search as transaction ID
    if query.len() == 64 { // Assuming 64-character hex hash
        if let Ok(_transaction) = blockchain.get_transaction(query).await {
            results.push(SearchResult {
                result_type: "Transaction".to_string(),
                identifier: query.to_string(),
                description: "Transaction".to_string(),
                url: format!("/tx/{}", query),
            });
        }
    }

    // Try to search as address
    if query.starts_with("zarza1") && query.len() > 10 {
        let balance = blockchain.get_balance(query).await.unwrap_or(0);
        results.push(SearchResult {
            result_type: "Address".to_string(),
            identifier: query.to_string(),
            description: format!("Balance: {} ZARZA", balance as f64 / 100_000_000.0),
            url: format!("/address/{}", query),
        });
    }

    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use zarza_core::{Config, Storage};
    use tempfile::TempDir;

    #[tokio::test]
    async fn test_get_blockchain_stats() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();
        let blockchain = Arc::new(Blockchain::new(storage, config.consensus).await.unwrap());
        let mempool = Arc::new(Mempool::new(1000, 100000));

        let stats = get_blockchain_stats(&blockchain, &mempool).await.unwrap();
        assert_eq!(stats.height, 0); // Genesis block
        assert_eq!(stats.mempool_transactions, 0);
    }

    #[tokio::test]
    async fn test_get_recent_blocks() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();
        let blockchain = Arc::new(Blockchain::new(storage, config.consensus).await.unwrap());

        let blocks = get_recent_blocks(&blockchain, 5).await.unwrap();
        assert!(blocks.len() <= 5);
    }

    #[tokio::test]
    async fn test_perform_search() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();
        let blockchain = Arc::new(Blockchain::new(storage, config.consensus).await.unwrap());

        let results = perform_search(&blockchain, "0").await;
        assert!(results.len() <= 1); // Might find genesis block
    }
}