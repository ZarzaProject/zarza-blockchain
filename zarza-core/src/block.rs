use serde::{Deserialize, Serialize};
use chrono::{DateTime, Utc};
use crate::transaction::Transaction;
use crate::crypto::hash_data;
use crate::error::{Result, ZarzaError};
use zrzhash::ZrzHash;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Block {
    pub header: BlockHeader,
    pub transactions: Vec<Transaction>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockHeader {
    pub version: u32,
    pub previous_hash: String,
    pub merkle_root: String,
    pub timestamp: DateTime<Utc>,
    pub difficulty: u64,
    pub nonce: u64,
    pub height: u64,
    pub hash: String,
}

impl Block {
    pub fn new(
        previous_hash: String,
        transactions: Vec<Transaction>,
        difficulty: u64,
        height: u64,
    ) -> Self {
        let merkle_root = Self::calculate_merkle_root(&transactions);
        let timestamp = Utc::now();
        
        let header = BlockHeader {
            version: 1,
            previous_hash,
            merkle_root,
            timestamp,
            difficulty,
            nonce: 0,
            height,
            hash: String::new(),
        };

        Self {
            header,
            transactions,
        }
    }

    pub fn genesis_block() -> Self {
        let coinbase_tx = Transaction::coinbase(
            "zarza1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq".to_string(),
            50_000_000, // 50 ZARZA
            0,
        );

        let mut block = Self::new(
            "0".repeat(64),
            vec![coinbase_tx],
            1000,
            0,
        );

        // Mine the genesis block
        block.mine();
        block
    }

    pub fn calculate_merkle_root(transactions: &[Transaction]) -> String {
        if transactions.is_empty() {
            return "0".repeat(64);
        }

        let mut hashes: Vec<String> = transactions
            .iter()
            .map(|tx| tx.calculate_hash())
            .collect();

        while hashes.len() > 1 {
            let mut next_level = Vec::new();
            
            for chunk in hashes.chunks(2) {
                let combined = if chunk.len() == 2 {
                    format!("{}{}", chunk[0], chunk[1])
                } else {
                    format!("{}{}", chunk[0], chunk[0]) // Duplicate if odd number
                };
                next_level.push(hash_data(combined.as_bytes()));
            }
            
            hashes = next_level;
        }

        hashes[0].clone()
    }

    pub fn calculate_hash(&self) -> String {
        let header_data = format!(
            "{}{}{}{}{}{}{}",
            self.header.version,
            self.header.previous_hash,
            self.header.merkle_root,
            self.header.timestamp.timestamp(),
            self.header.difficulty,
            self.header.nonce,
            self.header.height
        );
        
        let zrz_hasher = ZrzHash::new(3, self.header.difficulty);
        zrz_hasher.hash(header_data.as_bytes())
    }

    pub fn mine(&mut self) {
        let header_data = format!(
            "{}{}{}{}{}{}",
            self.header.version,
            self.header.previous_hash,
            self.header.merkle_root,
            self.header.timestamp.timestamp(),
            self.header.difficulty,
            self.header.height
        );

        let zrz_hasher = ZrzHash::new(3, self.header.difficulty);
        let (nonce, hash) = zrz_hasher.mine_block(header_data.as_bytes());
        
        self.header.nonce = nonce;
        self.header.hash = hash;
    }

    pub fn validate(&self) -> Result<()> {
        // Validate block header
        self.validate_header()?;
        
        // Validate transactions
        self.validate_transactions()?;
        
        // Validate merkle root
        let calculated_merkle_root = Self::calculate_merkle_root(&self.transactions);
        if calculated_merkle_root != self.header.merkle_root {
            return Err(ZarzaError::InvalidBlock("Invalid merkle root".to_string()));
        }

        Ok(())
    }

    fn validate_header(&self) -> Result<()> {
        // Check if hash meets difficulty
        let zrz_hasher = ZrzHash::new(3, self.header.difficulty);
        if !zrz_hasher.meets_difficulty(&self.header.hash) {
            return Err(ZarzaError::InvalidBlock("Hash doesn't meet difficulty".to_string()));
        }

        // Verify hash is correct
        let calculated_hash = self.calculate_hash();
        if calculated_hash != self.header.hash {
            return Err(ZarzaError::InvalidBlock("Invalid block hash".to_string()));
        }

        // Check timestamp is reasonable (not too far in future)
        let now = Utc::now();
        if self.header.timestamp > now + chrono::Duration::hours(2) {
            return Err(ZarzaError::InvalidBlock("Block timestamp too far in future".to_string()));
        }

        Ok(())
    }

    fn validate_transactions(&self) -> Result<()> {
        if self.transactions.is_empty() {
            return Err(ZarzaError::InvalidBlock("Block has no transactions".to_string()));
        }

        // First transaction should be coinbase
        if !self.transactions[0].is_coinbase() {
            return Err(ZarzaError::InvalidBlock("First transaction is not coinbase".to_string()));
        }

        // Only first transaction should be coinbase
        for (i, tx) in self.transactions.iter().enumerate() {
            if i > 0 && tx.is_coinbase() {
                return Err(ZarzaError::InvalidBlock("Multiple coinbase transactions".to_string()));
            }
            
            // Validate each transaction
            tx.validate()?;
        }

        Ok(())
    }

    pub fn get_size(&self) -> usize {
        serde_json::to_string(self).unwrap().len()
    }

    pub fn get_transaction_fees(&self) -> u64 {
        self.transactions
            .iter()
            .skip(1) // Skip coinbase
            .map(|tx| tx.fee)
            .sum()
    }

    pub fn has_transaction(&self, tx_id: &str) -> bool {
        self.transactions.iter().any(|tx| tx.id == tx_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transaction::TransactionOutput;

    #[test]
    fn test_genesis_block() {
        let genesis = Block::genesis_block();
        
        assert_eq!(genesis.header.height, 0);
        assert_eq!(genesis.header.previous_hash, "0".repeat(64));
        assert_eq!(genesis.transactions.len(), 1);
        assert!(genesis.transactions[0].is_coinbase());
    }

    #[test]
    fn test_merkle_root_calculation() {
        let tx1 = Transaction::coinbase("addr1".to_string(), 50, 1);
        let tx2 = Transaction::new(
            vec![],
            vec![TransactionOutput::new("addr2".to_string(), 25)],
            1
        );

        let merkle_root = Block::calculate_merkle_root(&[tx1, tx2]);
        assert!(!merkle_root.is_empty());
        assert_eq!(merkle_root.len(), 64); // SHA-256 hex string
    }

    #[test]
    fn test_block_creation_and_mining() {
        let coinbase_tx = Transaction::coinbase("miner_addr".to_string(), 50, 1);
        let mut block = Block::new(
            "prev_hash".to_string(),
            vec![coinbase_tx],
            1000,
            1
        );

        block.mine();
        
        assert!(block.header.nonce > 0);
        assert!(!block.header.hash.is_empty());
        assert!(block.validate().is_ok());
    }
}