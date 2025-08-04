use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use crate::transaction::{Transaction, UTXO};
use crate::error::{Result, ZarzaError};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UTXOSet {
    utxos: HashMap<String, UTXO>, // key: "tx_id:output_index"
}

impl UTXOSet {
    pub fn new() -> Self {
        Self {
            utxos: HashMap::new(),
        }
    }

    pub fn add_utxo(&mut self, utxo: UTXO) {
        let key = format!("{}:{}", utxo.tx_id, utxo.output_index);
        self.utxos.insert(key, utxo);
    }

    pub fn remove_utxo(&mut self, tx_id: &str, output_index: u32) -> Option<UTXO> {
        let key = format!("{}:{}", tx_id, output_index);
        self.utxos.remove(&key)
    }

    pub fn get_utxo(&self, tx_id: &str, output_index: u32) -> Option<&UTXO> {
        let key = format!("{}:{}", tx_id, output_index);
        self.utxos.get(&key)
    }

    pub fn get_utxos_for_address(&self, address: &str) -> Vec<&UTXO> {
        self.utxos
            .values()
            .filter(|utxo| utxo.address == address && !utxo.is_spent)
            .collect()
    }

    pub fn get_balance(&self, address: &str) -> u64 {
        self.get_utxos_for_address(address)
            .iter()
            .map(|utxo| utxo.amount)
            .sum()
    }

    pub fn apply_transaction(&mut self, transaction: &Transaction) -> Result<()> {
        // Remove spent UTXOs
        for input in &transaction.inputs {
            let key = format!("{}:{}", input.previous_tx_id, input.output_index);
            if let Some(mut utxo) = self.utxos.remove(&key) {
                utxo.spend();
                // In a real implementation, you might want to keep spent UTXOs for audit
            } else {
                return Err(ZarzaError::InvalidTransaction(
                    format!("UTXO not found: {}", key)
                ));
            }
        }

        // Add new UTXOs
        for (index, output) in transaction.outputs.iter().enumerate() {
            let utxo = UTXO::new(
                transaction.id.clone(),
                index as u32,
                output.address.clone(),
                output.amount,
            );
            self.add_utxo(utxo);
        }

        Ok(())
    }

    pub fn validate_transaction(&self, transaction: &Transaction) -> Result<()> {
        if transaction.is_coinbase() {
            return Ok(()); // Coinbase transactions don't spend UTXOs
        }

        let mut input_value = 0u64;

        // Check all inputs exist and are unspent
        for input in &transaction.inputs {
            let utxo = self.get_utxo(&input.previous_tx_id, input.output_index)
                .ok_or(ZarzaError::InvalidTransaction("UTXO not found".to_string()))?;

            if utxo.is_spent {
                return Err(ZarzaError::InvalidTransaction("UTXO already spent".to_string()));
            }

            input_value += utxo.amount;
        }

        // Check output value doesn't exceed input value
        let output_value = transaction.get_output_value();
        if output_value + transaction.fee > input_value {
            return Err(ZarzaError::InvalidTransaction("Output exceeds input".to_string()));
        }

        Ok(())
    }

    pub fn find_spendable_utxos(&self, address: &str, amount: u64) -> Result<Vec<&UTXO>> {
        let mut selected_utxos = Vec::new();
        let mut total_value = 0u64;

        let mut available_utxos: Vec<&UTXO> = self.get_utxos_for_address(address);
        // Sort by amount (largest first for efficiency)
        available_utxos.sort_by(|a, b| b.amount.cmp(&a.amount));

        for utxo in available_utxos {
            selected_utxos.push(utxo);
            total_value += utxo.amount;

            if total_value >= amount {
                break;
            }
        }

        if total_value < amount {
            return Err(ZarzaError::InsufficientFunds);
        }

        Ok(selected_utxos)
    }

    pub fn size(&self) -> usize {
        self.utxos.len()
    }

    pub fn is_empty(&self) -> bool {
        self.utxos.is_empty()
    }

    pub fn total_value(&self) -> u64 {
        self.utxos.values().map(|utxo| utxo.amount).sum()
    }

    pub fn get_all_utxos(&self) -> Vec<&UTXO> {
        self.utxos.values().collect()
    }

    pub fn get_addresses(&self) -> Vec<String> {
        let mut addresses: Vec<String> = self.utxos
            .values()
            .map(|utxo| utxo.address.clone())
            .collect();
        addresses.sort();
        addresses.dedup();
        addresses
    }

    pub fn merge(&mut self, other: UTXOSet) {
        for (key, utxo) in other.utxos {
            self.utxos.insert(key, utxo);
        }
    }

    pub fn clone_subset(&self, addresses: &[String]) -> UTXOSet {
        let mut subset = UTXOSet::new();
        
        for utxo in self.utxos.values() {
            if addresses.contains(&utxo.address) {
                subset.add_utxo(utxo.clone());
            }
        }

        subset
    }
}

impl Default for UTXOSet {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transaction::{TransactionInput, TransactionOutput};
    use crate::crypto::ZarzaKeypair;

    #[test]
    fn test_utxo_set_creation() {
        let utxo_set = UTXOSet::new();
        assert!(utxo_set.is_empty());
        assert_eq!(utxo_set.size(), 0);
    }

    #[test]
    fn test_add_and_get_utxo() {
        let mut utxo_set = UTXOSet::new();
        let utxo = UTXO::new("tx1".to_string(), 0, "addr1".to_string(), 100);
        
        utxo_set.add_utxo(utxo.clone());
        
        assert_eq!(utxo_set.size(), 1);
        let retrieved = utxo_set.get_utxo("tx1", 0).unwrap();
        assert_eq!(retrieved.amount, 100);
        assert_eq!(retrieved.address, "addr1");
    }

    #[test]
    fn test_balance_calculation() {
        let mut utxo_set = UTXOSet::new();
        
        utxo_set.add_utxo(UTXO::new("tx1".to_string(), 0, "addr1".to_string(), 100));
        utxo_set.add_utxo(UTXO::new("tx2".to_string(), 0, "addr1".to_string(), 50));
        utxo_set.add_utxo(UTXO::new("tx3".to_string(), 0, "addr2".to_string(), 75));
        
        assert_eq!(utxo_set.get_balance("addr1"), 150);
        assert_eq!(utxo_set.get_balance("addr2"), 75);
        assert_eq!(utxo_set.get_balance("addr3"), 0);
    }

    #[test]
    fn test_find_spendable_utxos() {
        let mut utxo_set = UTXOSet::new();
        
        utxo_set.add_utxo(UTXO::new("tx1".to_string(), 0, "addr1".to_string(), 100));
        utxo_set.add_utxo(UTXO::new("tx2".to_string(), 0, "addr1".to_string(), 50));
        utxo_set.add_utxo(UTXO::new("tx3".to_string(), 0, "addr1".to_string(), 25));
        
        let spendable = utxo_set.find_spendable_utxos("addr1", 120).unwrap();
        let total: u64 = spendable.iter().map(|utxo| utxo.amount).sum();
        
        assert!(total >= 120);
        assert!(spendable.len() >= 2); // Should need at least 2 UTXOs
    }

    #[test]
    fn test_insufficient_funds() {
        let mut utxo_set = UTXOSet::new();
        utxo_set.add_utxo(UTXO::new("tx1".to_string(), 0, "addr1".to_string(), 50));
        
        let result = utxo_set.find_spendable_utxos("addr1", 100);
        assert!(matches!(result, Err(ZarzaError::InsufficientFunds)));
    }

    #[test]
    fn test_apply_transaction() {
        let mut utxo_set = UTXOSet::new();
        let keypair = ZarzaKeypair::generate();
        
        // Add initial UTXO
        utxo_set.add_utxo(UTXO::new("tx0".to_string(), 0, "addr1".to_string(), 100));
        
        // Create transaction that spends the UTXO
        let input = TransactionInput::new(
            "tx0".to_string(),
            0,
            "signature".to_string(),
            keypair.public_key.clone(),
        );
        let output = TransactionOutput::new("addr2".to_string(), 90);
        let mut tx = Transaction::new(vec![input], vec![output], 10);
        tx.sign(&keypair).unwrap();
        
        // Apply transaction
        utxo_set.apply_transaction(&tx).unwrap();
        
        // Check that old UTXO is removed and new one is added
        assert!(utxo_set.get_utxo("tx0", 0).is_none());
        assert!(utxo_set.get_utxo(&tx.id, 0).is_some());
        assert_eq!(utxo_set.get_balance("addr1"), 0);
        assert_eq!(utxo_set.get_balance("addr2"), 90);
    }
}