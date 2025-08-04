use serde::{Deserialize, Serialize};
use chrono::{DateTime, Utc};
use uuid::Uuid;
use crate::crypto::{hash_data, verify_signature};
use crate::error::{Result, ZarzaError};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Transaction {
    pub id: String,
    pub inputs: Vec<TransactionInput>,
    pub outputs: Vec<TransactionOutput>,
    pub timestamp: DateTime<Utc>,
    pub fee: u64,
    pub signature: Option<String>,
    pub public_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionInput {
    pub previous_tx_id: String,
    pub output_index: u32,
    pub signature: String,
    pub public_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionOutput {
    pub address: String,
    pub amount: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UTXO {
    pub tx_id: String,
    pub output_index: u32,
    pub address: String,
    pub amount: u64,
    pub is_spent: bool,
}

impl Transaction {
    pub fn new(inputs: Vec<TransactionInput>, outputs: Vec<TransactionOutput>, fee: u64) -> Self {
        let id = Uuid::new_v4().to_string();
        
        Self {
            id,
            inputs,
            outputs,
            timestamp: Utc::now(),
            fee,
            signature: None,
            public_key: None,
        }
    }

    pub fn coinbase(address: String, amount: u64, block_height: u64) -> Self {
        let id = format!("coinbase_{}", block_height);
        
        Self {
            id,
            inputs: vec![], // Coinbase has no inputs
            outputs: vec![TransactionOutput { address, amount }],
            timestamp: Utc::now(),
            fee: 0,
            signature: None,
            public_key: None,
        }
    }

    pub fn calculate_hash(&self) -> String {
        let mut tx_data = self.clone();
        tx_data.signature = None; // Remove signature for hash calculation
        
        let serialized = serde_json::to_string(&tx_data).unwrap();
        hash_data(serialized.as_bytes())
    }

    pub fn sign(&mut self, keypair: &crate::crypto::ZarzaKeypair) -> Result<()> {
        let hash = self.calculate_hash();
        self.signature = Some(keypair.sign(hash.as_bytes())?);
        self.public_key = Some(keypair.public_key.clone());
        Ok(())
    }

    pub fn verify_signature(&self) -> Result<bool> {
        if self.is_coinbase() {
            return Ok(true); // Coinbase transactions don't need signatures
        }

        let signature = self.signature.as_ref()
            .ok_or(ZarzaError::InvalidTransaction("Missing signature".to_string()))?;
        
        let public_key = self.public_key.as_ref()
            .ok_or(ZarzaError::InvalidTransaction("Missing public key".to_string()))?;

        let hash = self.calculate_hash();
        verify_signature(public_key, hash.as_bytes(), signature)
    }

    pub fn is_coinbase(&self) -> bool {
        self.inputs.is_empty()
    }

    pub fn get_input_value(&self) -> u64 {
        // This would need to be calculated by looking up UTXOs
        // For now, we'll return 0 for coinbase transactions
        if self.is_coinbase() {
            0
        } else {
            // In a real implementation, you'd sum up the values of all input UTXOs
            0
        }
    }

    pub fn get_output_value(&self) -> u64 {
        self.outputs.iter().map(|output| output.amount).sum()
    }

    pub fn validate(&self) -> Result<()> {
        // Basic validation
        if self.outputs.is_empty() {
            return Err(ZarzaError::InvalidTransaction("No outputs".to_string()));
        }

        // Check for negative amounts
        for output in &self.outputs {
            if output.amount == 0 {
                return Err(ZarzaError::InvalidTransaction("Zero amount output".to_string()));
            }
        }

        // Verify signature
        if !self.verify_signature()? {
            return Err(ZarzaError::InvalidSignature);
        }

        // For non-coinbase transactions, check inputs
        if !self.is_coinbase() {
            if self.inputs.is_empty() {
                return Err(ZarzaError::InvalidTransaction("No inputs for non-coinbase transaction".to_string()));
            }

            // Verify input signatures
            for input in &self.inputs {
                if !verify_signature(&input.public_key, self.id.as_bytes(), &input.signature)? {
                    return Err(ZarzaError::InvalidSignature);
                }
            }
        }

        Ok(())
    }

    pub fn get_size(&self) -> usize {
        serde_json::to_string(self).unwrap().len()
    }
}

impl TransactionInput {
    pub fn new(previous_tx_id: String, output_index: u32, signature: String, public_key: String) -> Self {
        Self {
            previous_tx_id,
            output_index,
            signature,
            public_key,
        }
    }
}

impl TransactionOutput {
    pub fn new(address: String, amount: u64) -> Self {
        Self { address, amount }
    }
}

impl UTXO {
    pub fn new(tx_id: String, output_index: u32, address: String, amount: u64) -> Self {
        Self {
            tx_id,
            output_index,
            address,
            amount,
            is_spent: false,
        }
    }

    pub fn spend(&mut self) {
        self.is_spent = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::ZarzaKeypair;

    #[test]
    fn test_transaction_creation() {
        let outputs = vec![TransactionOutput::new("test_address".to_string(), 100)];
        let tx = Transaction::new(vec![], outputs, 1);
        
        assert!(!tx.id.is_empty());
        assert_eq!(tx.outputs.len(), 1);
        assert_eq!(tx.fee, 1);
    }

    #[test]
    fn test_coinbase_transaction() {
        let tx = Transaction::coinbase("miner_address".to_string(), 50, 1);
        
        assert!(tx.is_coinbase());
        assert_eq!(tx.outputs.len(), 1);
        assert_eq!(tx.outputs[0].amount, 50);
    }

    #[test]
    fn test_transaction_signing() {
        let keypair = ZarzaKeypair::generate();
        let outputs = vec![TransactionOutput::new("test_address".to_string(), 100)];
        let mut tx = Transaction::new(vec![], outputs, 1);
        
        tx.sign(&keypair).unwrap();
        
        assert!(tx.signature.is_some());
        assert!(tx.public_key.is_some());
        assert!(tx.verify_signature().unwrap());
    }
}