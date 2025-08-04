use std::sync::Arc;
use std::net::SocketAddr;
use warp::Filter;
use tracing::{info, error};

use zarza_core::{Blockchain, Mempool};
use zarza_core::error::{Result, ZarzaError};
use crate::handlers::*;
use crate::api::*;

pub struct ExplorerServer {
    listen_addr: String,
    port: u16,
    blockchain: Arc<Blockchain>,
    mempool: Arc<Mempool>,
}

impl ExplorerServer {
    pub fn new(
        listen_addr: String,
        port: u16,
        blockchain: Arc<Blockchain>,
        mempool: Arc<Mempool>,
    ) -> Self {
        Self {
            listen_addr,
            port,
            blockchain,
            mempool,
        }
    }

    pub async fn start(&self) -> Result<()> {
        let addr: SocketAddr = format!("{}:{}", self.listen_addr, self.port)
            .parse()
            .map_err(|e| ZarzaError::NetworkError(format!("Invalid explorer address: {}", e)))?;

        info!("Starting Zarza Explorer on {}", addr);

        // Static files
        let static_files = warp::path("static")
            .and(warp::fs::dir("static"));

        // Web interface routes
        let web_routes = self.create_web_routes();
        
        // API routes
        let api_routes = self.create_api_routes();

        // Combine all routes
        let routes = static_files
            .or(web_routes)
            .or(api_routes)
            .with(warp::log("zarza_explorer"));

        // Start server
        warp::serve(routes)
            .run(addr)
            .await;

        Ok(())
    }

    fn create_web_routes(&self) -> impl Filter<Extract = impl warp::Reply, Error = warp::Rejection> + Clone {
        let blockchain = Arc::clone(&self.blockchain);
        let mempool = Arc::clone(&self.mempool);

        // Home page
        let home = warp::path::end()
            .and(warp::get())
            .and(with_blockchain(Arc::clone(&blockchain)))
            .and(with_mempool(Arc::clone(&mempool)))
            .and_then(home_handler);

        // Block details page
        let block_page = warp::path!("block" / String)
            .and(warp::get())
            .and(with_blockchain(Arc::clone(&blockchain)))
            .and_then(block_page_handler);

        // Transaction details page
        let tx_page = warp::path!("tx" / String)
            .and(warp::get())
            .and(with_blockchain(Arc::clone(&blockchain)))
            .and_then(transaction_page_handler);

        // Address details page
        let address_page = warp::path!("address" / String)
            .and(warp::get())
            .and(with_blockchain(Arc::clone(&blockchain)))
            .and_then(address_page_handler);

        // Blocks list page
        let blocks_page = warp::path("blocks")
            .and(warp::get())
            .and(warp::query::<std::collections::HashMap<String, String>>())
            .and(with_blockchain(Arc::clone(&blockchain)))
            .and_then(blocks_page_handler);

        // Mempool page
        let mempool_page = warp::path("mempool")
            .and(warp::get())
            .and(with_mempool(Arc::clone(&mempool)))
            .and_then(mempool_page_handler);

        // Search functionality
        let search = warp::path("search")
            .and(warp::get())
            .and(warp::query::<std::collections::HashMap<String, String>>())
            .and(with_blockchain(Arc::clone(&blockchain)))
            .and_then(search_handler);

        home.or(block_page)
            .or(tx_page)
            .or(address_page)
            .or(blocks_page)
            .or(mempool_page)
            .or(search)
    }

    fn create_api_routes(&self) -> impl Filter<Extract = impl warp::Reply, Error = warp::Rejection> + Clone {
        let blockchain = Arc::clone(&self.blockchain);
        let mempool = Arc::clone(&self.mempool);

        // API endpoints for AJAX requests
        let api_stats = warp::path!("api" / "stats")
            .and(warp::get())
            .and(with_blockchain(Arc::clone(&blockchain)))
            .and(with_mempool(Arc::clone(&mempool)))
            .and_then(api_stats_handler);

        let api_recent_blocks = warp::path!("api" / "blocks" / "recent")
            .and(warp::get())
            .and(warp::query::<std::collections::HashMap<String, String>>())
            .and(with_blockchain(Arc::clone(&blockchain)))
            .and_then(api_recent_blocks_handler);

        let api_recent_transactions = warp::path!("api" / "transactions" / "recent")
            .and(warp::get())
            .and(warp::query::<std::collections::HashMap<String, String>>())
            .and(with_blockchain(Arc::clone(&blockchain)))
            .and_then(api_recent_transactions_handler);

        let api_search = warp::path!("api" / "search" / String)
            .and(warp::get())
            .and(with_blockchain(Arc::clone(&blockchain)))
            .and_then(api_search_handler);

        api_stats
            .or(api_recent_blocks)
            .or(api_recent_transactions)
            .or(api_search)
    }
}

// Helper functions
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

#[cfg(test)]
mod tests {
    use super::*;
    use zarza_core::{Config, Storage};
    use tempfile::TempDir;

    #[tokio::test]
    async fn test_explorer_server_creation() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();
        let blockchain = Arc::new(Blockchain::new(storage, config.consensus).await.unwrap());
        let mempool = Arc::new(Mempool::new(1000, 100000));

        let explorer = ExplorerServer::new(
            "127.0.0.1".to_string(),
            8080,
            blockchain,
            mempool,
        );

        assert_eq!(explorer.listen_addr, "127.0.0.1");
        assert_eq!(explorer.port, 8080);
    }
}