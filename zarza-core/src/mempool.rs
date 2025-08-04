use std::collections::{HashMap, BTreeSet};
use tokio::sync::RwLock;
use crate::transaction::Transaction;
use crate::error::{Result, ZarzaError};

#[derive(Debug, Clone)]
struct MempoolEntry {
    transaction: Transaction,
    fee_per_byte: f64,
    timestamp: chrono::DateTime<chrono::Utc>,
}

pub struct Mempool {
    transactions: RwLock<HashMap<String, MempoolEntry>>,
    fee_ordered: RwLock<BTreeSet<(u64, String)>>, // (fee_per_byte * 1000, tx_id)
    max_size: usize,
    max_tx_size: usize,
}

impl Mempool {
    pub fn new(max_size: usize, max_tx_size: usize) -> Self {
        Self {
            transactions: RwLock::new(HashMap::new()),
            fee_ordered: RwLock::new(BTreeSet::new()),
            max_size,
            max_tx_size,
        }
    }

    pub async fn add_transaction(&self, transaction: Transaction) -> Result<()> {
        // Validate transaction
        transaction.validate()?;

        // Check transaction size
        let tx_size = transaction.get_size();
        if tx_size > self.max_tx_size {
            return Err(ZarzaError::InvalidTransaction("Transaction too large".to_string()));
        }

        // Check if transaction already exists
        let tx_id = transaction.id.clone();
        {
            let transactions = self.transactions.read().await;
            if transactions.contains_key(&tx_id) {
                return Err(ZarzaError::InvalidTransaction("Transaction already in mempool".to_string()));
            }
        }

        // Calculate fee per byte
        let fee_per_byte = transaction.fee as f64 / tx_size as f64;
        
        let entry = MempoolEntry {
            transaction,
            fee_per_byte,
            timestamp: chrono::Utc::now(),
        };

        // Add to mempool
        {
            let mut transactions = self.transactions.write().await;
            let mut fee_ordered = self.fee_ordered.write().await;

            // Check if mempool is full
            if transactions.len() >= self.max_size {
                // Remove lowest fee transaction
                if let Some((_, lowest_tx_id)) = fee_ordered.iter().next().cloned() {
                    if fee_per_byte > transactions.get(&lowest_tx_id).unwrap().fee_per_byte {
                        transactions.remove(&lowest_tx_id);
                        fee_ordered.remove(&((transactions.get(&lowest_tx_id).unwrap().fee_per_byte * 1000.0) as u64, lowest_tx_id));
                    } else {
                        return Err(ZarzaError::InvalidTransaction("Fee too low for mempool".to_string()));
                    }
                }
            }

            transactions.insert(tx_id.clone(), entry);
            fee_ordered.insert(((fee_per_byte * 1000.0) as u64, tx_id));
        }

        Ok(())
    }

    pub async fn remove_transaction(&self, tx_id: &str) -> Result<Transaction> {
        let mut transactions = self.transactions.write().await;
        let mut fee_ordered = self.fee_ordered.write().await;

        let entry = transactions.remove(tx_id)
            .ok_or(ZarzaError::TransactionNotFound(tx_id.to_string()))?;

        let fee_key = ((entry.fee_per_byte * 1000.0) as u64, tx_id.to_string());
        fee_ordered.remove(&fee_key);

        Ok(entry.transaction)
    }

    pub async fn get_transaction(&self, tx_id: &str) -> Result<Transaction> {
        let transactions = self.transactions.read().await;
        let entry = transactions.get(tx_id)
            .ok_or(ZarzaError::TransactionNotFound(tx_id.to_string()))?;
        
        Ok(entry.transaction.clone())
    }

    pub async fn has_transaction(&self, tx_id: &str) -> bool {
        let transactions = self.transactions.read().await;
        transactions.contains_key(tx_id)
    }

    pub async fn get_transactions_for_block(&self, max_block_size: usize) -> Vec<Transaction> {
        let transactions = self.transactions.read().await;
        let fee_ordered = self.fee_ordered.read().await;

        let mut selected_transactions = Vec::new();
        let mut total_size = 0;

        // Select transactions with highest fees first
        for (_, tx_id) in fee_ordered.iter().rev() {
            if let Some(entry) = transactions.get(tx_id) {
                let tx_size = entry.transaction.get_size();
                if total_size + tx_size <= max_block_size {
                    selected_transactions.push(entry.transaction.clone());
                    total_size += tx_size;
                } else {
                    break;
                }
            }
        }

        selected_transactions
    }

    pub async fn remove_transactions(&self, tx_ids: &[String]) -> Result<()> {
        let mut transactions = self.transactions.write().await;
        let mut fee_ordered = self.fee_ordered.write().await;

        for tx_id in tx_ids {
            if let Some(entry) = transactions.remove(tx_id) {
                let fee_key = ((entry.fee_per_byte * 1000.0) as u64, tx_id.clone());
                fee_ordered.remove(&fee_key);
            }
        }

        Ok(())
    }

    pub async fn get_mempool_info(&self) -> MempoolInfo {
        let transactions = self.transactions.read().await;
        let total_size: usize = transactions.values()
            .map(|entry| entry.transaction.get_size())
            .sum();

        let total_fees: u64 = transactions.values()
            .map(|entry| entry.transaction.fee)
            .sum();

        MempoolInfo {
            transaction_count: transactions.len(),
            total_size,
            total_fees,
            max_size: self.max_size,
        }
    }

    pub async fn clear_old_transactions(&self, max_age_hours: u64) -> Result<usize> {
        let mut transactions = self.transactions.write().await;
        let mut fee_ordered = self.fee_ordered.write().await;

        let cutoff_time = chrono::Utc::now() - chrono::Duration::hours(max_age_hours as i64);
        let mut removed_count = 0;

        let old_tx_ids: Vec<String> = transactions
            .iter()
            .filter(|(_, entry)| entry.timestamp < cutoff_time)
            .map(|(tx_id, _)| tx_id.clone())
            .collect();

        for tx_id in old_tx_ids {
            if let Some(entry) = transactions.remove(&tx_id) {
                let fee_key = ((entry.fee_per_byte * 1000.0) as u64, tx_id);
                fee_ordered.remove(&fee_key);
                removed_count += 1;
            }
        }

        Ok(removed_count)
    }

    pub async fn get_transaction_ids(&self) -> Vec<String> {
        let transactions = self.transactions.read().await;
        transactions.keys().cloned().collect()
    }

    pub async fn size(&self) -> usize {
        let transactions = self.transactions.read().await;
        transactions.len()
    }

    pub async fn is_empty(&self) -> bool {
        let transactions = self.transactions.read().await;
        transactions.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct MempoolInfo {
    pub transaction_count: usize,
    pub total_size: usize,
    pub total_fees: u64,
    pub max_size: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transaction::TransactionOutput;
    use crate::crypto::ZarzaKeypair;

    #[tokio::test]
    async fn test_mempool_creation() {
        let mempool = Mempool::new(1000, 100000);
        assert!(mempool.is_empty().await);
        assert_eq!(mempool.size().await, 0);
    }

    #[tokio::test]
    async fn test_add_transaction() {
        let mempool = Mempool::new(1000, 100000);
        let keypair = ZarzaKeypair::generate();
        
        let outputs = vec![TransactionOutput::new("test_addr".to_string(), 100)];
        let mut tx = Transaction::new(vec![], outputs, 10);
        tx.sign(&keypair).unwrap();

        let result = mempool.add_transaction(tx.clone()).await;
        assert!(result.is_ok());
        
        assert_eq!(mempool.size().await, 1);
        assert!(mempool.has_transaction(&tx.id).await);
    }

    #[tokio::test]
    async fn test_remove_transaction() {
        let mempool = Mempool::new(1000, 100000);
        let keypair = ZarzaKeypair::generate();
        
        let outputs = vec![TransactionOutput::new("test_addr".to_string(), 100)];
        let mut tx = Transaction::new(vec![], outputs, 10);
        tx.sign(&keypair).unwrap();

        mempool.add_transaction(tx.clone()).await.unwrap();
        
        let removed_tx = mempool.remove_transaction(&tx.id).await.unwrap();
        assert_eq!(removed_tx.id, tx.id);
        assert_eq!(mempool.size().await, 0);
    }

    #[tokio::test]
    async fn test_fee_ordering() {
        let mempool = Mempool::new(1000, 100000);
        let keypair = ZarzaKeypair::generate();
        
        // Add transaction with low fee
        let outputs1 = vec![TransactionOutput::new("addr1".to_string(), 100)];
        let mut tx1 = Transaction::new(vec![], outputs1, 1);
        tx1.sign(&keypair).unwrap();
        mempool.add_transaction(tx1).await.unwrap();

        // Add transaction with high fee
        let outputs2 = vec![TransactionOutput::new("addr2".to_string(), 100)];
        let mut tx2 = Transaction::new(vec![], outputs2, 100);
        tx2.sign(&keypair).unwrap();
        mempool.add_transaction(tx2.clone()).await.unwrap();

        let selected = mempool.get_transactions_for_block(100000).await;
        
        // High fee transaction should be first
        assert_eq!(selected[0].id, tx2.id);
    }
}