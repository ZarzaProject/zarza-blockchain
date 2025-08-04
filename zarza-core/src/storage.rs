use rocksdb::{DB, Options, ColumnFamily, ColumnFamilyDescriptor};
use serde::{Serialize, Deserialize};
use std::path::Path;
use crate::block::Block;
use crate::transaction::{Transaction, UTXO};
use crate::error::{Result, ZarzaError};
use crate::config::StorageConfig;

const CF_BLOCKS: &str = "blocks";
const CF_TRANSACTIONS: &str = "transactions";
const CF_UTXOS: &str = "utxos";
const CF_SPENT_UTXOS: &str = "spent_utxos";
const CF_METADATA: &str = "metadata";

pub struct Storage {
    db: DB,
}

impl Storage {
    pub async fn new(data_dir: &str, config: &StorageConfig) -> Result<Self> {
        let path = Path::new(data_dir);
        std::fs::create_dir_all(path)
            .map_err(|e| ZarzaError::StorageError(format!("Failed to create data directory: {}", e)))?;

        let mut opts = Options::default();
        opts.create_if_missing(true);
        opts.create_missing_column_families(true);
        opts.set_max_open_files(config.max_open_files);
        
        // Configure cache
        let cache = rocksdb::Cache::new_lru_cache(config.cache_size);
        opts.set_row_cache(&cache);

        let cfs = vec![
            ColumnFamilyDescriptor::new(CF_BLOCKS, Options::default()),
            ColumnFamilyDescriptor::new(CF_TRANSACTIONS, Options::default()),
            ColumnFamilyDescriptor::new(CF_UTXOS, Options::default()),
            ColumnFamilyDescriptor::new(CF_SPENT_UTXOS, Options::default()),
            ColumnFamilyDescriptor::new(CF_METADATA, Options::default()),
        ];

        let db = DB::open_cf_descriptors(&opts, path, cfs)
            .map_err(|e| ZarzaError::StorageError(format!("Failed to open database: {}", e)))?;

        Ok(Self { db })
    }

    pub async fn store_block(&self, block: &Block) -> Result<()> {
        let cf = self.get_cf(CF_BLOCKS)?;
        let serialized = serde_json::to_vec(block)
            .map_err(|e| ZarzaError::SerializationError(e.to_string()))?;

        // Store by hash
        self.db.put_cf(&cf, &block.header.hash, &serialized)
            .map_err(|e| ZarzaError::StorageError(e.to_string()))?;

        // Store by height
        let height_key = format!("height:{}", block.header.height);
        self.db.put_cf(&cf, height_key, &block.header.hash)
            .map_err(|e| ZarzaError::StorageError(e.to_string()))?;

        // Update blockchain height
        self.update_blockchain_height(block.header.height).await?;

        // Store transactions
        for tx in &block.transactions {
            self.store_transaction(tx).await?;
        }

        Ok(())
    }

    pub async fn get_block(&self, hash: &str) -> Result<Block> {
        let cf = self.get_cf(CF_BLOCKS)?;
        let data = self.db.get_cf(&cf, hash)
            .map_err(|e| ZarzaError::StorageError(e.to_string()))?
            .ok_or(ZarzaError::BlockNotFound(hash.to_string()))?;

        let block: Block = serde_json::from_slice(&data)
            .map_err(|e| ZarzaError::SerializationError(e.to_string()))?;

        Ok(block)
    }

    pub async fn get_block_by_height(&self, height: u64) -> Result<Block> {
        let cf = self.get_cf(CF_BLOCKS)?;
        let height_key = format!("height:{}", height);
        
        let hash = self.db.get_cf(&cf, height_key)
            .map_err(|e| ZarzaError::StorageError(e.to_string()))?
            .ok_or(ZarzaError::BlockNotFound(format!("height:{}", height)))?;

        let hash_str = String::from_utf8(hash)
            .map_err(|e| ZarzaError::SerializationError(e.to_string()))?;

        self.get_block(&hash_str).await
    }

    pub async fn store_transaction(&self, tx: &Transaction) -> Result<()> {
        let cf = self.get_cf(CF_TRANSACTIONS)?;
        let serialized = serde_json::to_vec(tx)
            .map_err(|e| ZarzaError::SerializationError(e.to_string()))?;

        self.db.put_cf(&cf, &tx.id, &serialized)
            .map_err(|e| ZarzaError::StorageError(e.to_string()))?;

        Ok(())
    }

    pub async fn get_transaction(&self, tx_id: &str) -> Result<Transaction> {
        let cf = self.get_cf(CF_TRANSACTIONS)?;
        let data = self.db.get_cf(&cf, tx_id)
            .map_err(|e| ZarzaError::StorageError(e.to_string()))?
            .ok_or(ZarzaError::TransactionNotFound(tx_id.to_string()))?;

        let tx: Transaction = serde_json::from_slice(&data)
            .map_err(|e| ZarzaError::SerializationError(e.to_string()))?;

        Ok(tx)
    }

    pub async fn has_transaction(&self, tx_id: &str) -> Result<bool> {
        let cf = self.get_cf(CF_TRANSACTIONS)?;
        let exists = self.db.get_cf(&cf, tx_id)
            .map_err(|e| ZarzaError::StorageError(e.to_string()))?
            .is_some();

        Ok(exists)
    }

    pub async fn store_utxo(&self, utxo_key: &str, utxo: &UTXO) -> Result<()> {
        let cf = self.get_cf(CF_UTXOS)?;
        let serialized = serde_json::to_vec(utxo)
            .map_err(|e| ZarzaError::SerializationError(e.to_string()))?;

        self.db.put_cf(&cf, utxo_key, &serialized)
            .map_err(|e| ZarzaError::StorageError(e.to_string()))?;

        Ok(())
    }

    pub async fn get_utxo(&self, utxo_key: &str) -> Result<Option<UTXO>> {
        let cf = self.get_cf(CF_UTXOS)?;
        let data = self.db.get_cf(&cf, utxo_key)
            .map_err(|e| ZarzaError::StorageError(e.to_string()))?;

        if let Some(data) = data {
            let utxo: UTXO = serde_json::from_slice(&data)
                .map_err(|e| ZarzaError::SerializationError(e.to_string()))?;
            Ok(Some(utxo))
        } else {
            Ok(None)
        }
    }

    pub async fn remove_utxo(&self, utxo_key: &str) -> Result<()> {
        let cf = self.get_cf(CF_UTXOS)?;
        self.db.delete_cf(&cf, utxo_key)
            .map_err(|e| ZarzaError::StorageError(e.to_string()))?;

        Ok(())
    }

    pub async fn store_spent_utxo(&self, utxo: &UTXO) -> Result<()> {
        let cf = self.get_cf(CF_SPENT_UTXOS)?;
        let utxo_key = format!("{}:{}", utxo.tx_id, utxo.output_index);
        let serialized = serde_json::to_vec(utxo)
            .map_err(|e| ZarzaError::SerializationError(e.to_string()))?;

        self.db.put_cf(&cf, utxo_key, &serialized)
            .map_err(|e| ZarzaError::StorageError(e.to_string()))?;

        Ok(())
    }

    pub async fn get_blockchain_height(&self) -> Result<u64> {
        let cf = self.get_cf(CF_METADATA)?;
        let data = self.db.get_cf(&cf, b"blockchain_height")
            .map_err(|e| ZarzaError::StorageError(e.to_string()))?;

        if let Some(data) = data {
            let height_str = String::from_utf8(data)
                .map_err(|e| ZarzaError::SerializationError(e.to_string()))?;
            let height: u64 = height_str.parse()
                .map_err(|e| ZarzaError::SerializationError(e.to_string()))?;
            Ok(height)
        } else {
            Ok(0)
        }
    }

    async fn update_blockchain_height(&self, height: u64) -> Result<()> {
        let cf = self.get_cf(CF_METADATA)?;
        self.db.put_cf(&cf, b"blockchain_height", height.to_string())
            .map_err(|e| ZarzaError::StorageError(e.to_string()))?;

        Ok(())
    }

    pub async fn get_blocks_range(&self, start_height: u64, end_height: u64) -> Result<Vec<Block>> {
        let mut blocks = Vec::new();
        
        for height in start_height..=end_height {
            match self.get_block_by_height(height).await {
                Ok(block) => blocks.push(block),
                Err(ZarzaError::BlockNotFound(_)) => break,
                Err(e) => return Err(e),
            }
        }

        Ok(blocks)
    }

    pub async fn get_transactions_by_address(&self, address: &str, limit: usize) -> Result<Vec<Transaction>> {
        // This is a simplified implementation
        // In a production system, you'd want to index transactions by address
        let mut transactions = Vec::new();
        let height = self.get_blockchain_height().await?;

        for h in (0..=height).rev() {
            if transactions.len() >= limit {
                break;
            }

            let block = self.get_block_by_height(h).await?;
            for tx in block.transactions {
                // Check if transaction involves the address
                let involves_address = tx.outputs.iter().any(|output| output.address == address) ||
                    tx.inputs.iter().any(|input| {
                        // This would require looking up the input's address
                        // For now, we'll skip this check
                        false
                    });

                if involves_address {
                    transactions.push(tx);
                    if transactions.len() >= limit {
                        break;
                    }
                }
            }
        }

        Ok(transactions)
    }

    fn get_cf(&self, name: &str) -> Result<&ColumnFamily> {
        self.db.cf_handle(name)
            .ok_or(ZarzaError::StorageError(format!("Column family {} not found", name)))
    }
}

impl Drop for Storage {
    fn drop(&mut self) {
        // RocksDB handles cleanup automatically
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::transaction::TransactionOutput;
    use tempfile::TempDir;

    #[tokio::test]
    async fn test_storage_creation() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await;
        assert!(storage.is_ok());
    }

    #[tokio::test]
    async fn test_block_storage_and_retrieval() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();

        let block = Block::genesis_block();
        let hash = block.header.hash.clone();

        storage.store_block(&block).await.unwrap();
        let retrieved_block = storage.get_block(&hash).await.unwrap();

        assert_eq!(block.header.hash, retrieved_block.header.hash);
        assert_eq!(block.header.height, retrieved_block.header.height);
    }

    #[tokio::test]
    async fn test_transaction_storage() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let storage = Storage::new(temp_dir.path().to_str().unwrap(), &config.storage).await.unwrap();

        let tx = Transaction::new(
            vec![],
            vec![TransactionOutput::new("test_addr".to_string(), 100)],
            1
        );
        let tx_id = tx.id.clone();

        storage.store_transaction(&tx).await.unwrap();
        let retrieved_tx = storage.get_transaction(&tx_id).await.unwrap();

        assert_eq!(tx.id, retrieved_tx.id);
        assert_eq!(tx.outputs.len(), retrieved_tx.outputs.len());
    }
}