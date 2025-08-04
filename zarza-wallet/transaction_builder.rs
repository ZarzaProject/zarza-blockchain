use std::collections::HashMap;
use zarza_core::{Transaction, TransactionInput, TransactionOutput, UTXO};
use zarza_core::error::{Result, ZarzaError};

pub struct TransactionBuilder {
    fee_rate: u64, // satoshis per byte
    dust_threshold: u64,
}

#[derive(Debug, Clone)]
pub struct TransactionRequest {
    pub outputs: Vec<TransactionOutput>,
    pub fee_rate: Option<u64>,
    pub subtract_fee_from_outputs: Vec<usize>, // indices of outputs to subtract fee from
    pub lock_time: Option<u32>,
    pub replace_by_fee: bool,
}

#[derive(Debug, Clone)]
pub struct CoinSelection {
    pub selected_utxos: Vec<UTXO>,
    pub total_input_value: u64,
    pub change_amount: u64,
    pub fee: u64,
    pub change_output: Option<TransactionOutput>,
}

impl TransactionBuilder {
    pub fn new() -> Self {
        Self {
            fee_rate: 10, // Default 10 sat/byte
            dust_threshold: 546, // Standard dust threshold
        }
    }

    pub fn with_fee_rate(mut self, fee_rate: u64) -> Self {
        self.fee_rate = fee_rate;
        self
    }

    pub fn with_dust_threshold(mut self, dust_threshold: u64) -> Self {
        self.dust_threshold = dust_threshold;
        self
    }

    pub fn build_transaction(
        &self,
        request: &TransactionRequest,
        available_utxos: &[UTXO],
        change_address: &str,
    ) -> Result<Transaction> {
        // Calculate total output value
        let total_output_value: u64 = request.outputs.iter().map(|o| o.amount).sum();
        
        if total_output_value == 0 {
            return Err(ZarzaError::InvalidTransaction("Total output value is zero".to_string()));
        }

        // Perform coin selection
        let coin_selection = self.select_coins(
            available_utxos,
            total_output_value,
            request.fee_rate.unwrap_or(self.fee_rate),
            change_address,
        )?;

        // Build inputs
        let inputs = self.build_inputs(&coin_selection.selected_utxos);

        // Build outputs
        let mut outputs = request.outputs.clone();
        
        // Add change output if needed
        if let Some(change_output) = coin_selection.change_output {
            outputs.push(change_output);
        }

        // Handle fee subtraction
        if !request.subtract_fee_from_outputs.is_empty() {
            self.subtract_fee_from_outputs(&mut outputs, &request.subtract_fee_from_outputs, coin_selection.fee)?;
        }

        // Create transaction
        let mut transaction = Transaction::new(inputs, outputs, coin_selection.fee);
        
        // Set lock time if specified
        if let Some(_lock_time) = request.lock_time {
            // In a real implementation, you would set the lock time on the transaction
        }

        Ok(transaction)
    }

    fn select_coins(
        &self,
        available_utxos: &[UTXO],
        target_value: u64,
        fee_rate: u64,
        change_address: &str,
    ) -> Result<CoinSelection> {
        // Filter out spent UTXOs
        let mut utxos: Vec<&UTXO> = available_utxos
            .iter()
            .filter(|utxo| !utxo.is_spent)
            .collect();

        if utxos.is_empty() {
            return Err(ZarzaError::InsufficientFunds);
        }

        // Sort UTXOs by value (largest first for efficiency)
        utxos.sort_by(|a, b| b.amount.cmp(&a.amount));

        // Try different coin selection strategies
        self.select_coins_greedy(&utxos, target_value, fee_rate, change_address)
            .or_else(|_| self.select_coins_knapsack(&utxos, target_value, fee_rate, change_address))
    }

    fn select_coins_greedy(
        &self,
        utxos: &[&UTXO],
        target_value: u64,
        fee_rate: u64,
        change_address: &str,
    ) -> Result<CoinSelection> {
        let mut selected_utxos = Vec::new();
        let mut total_input_value = 0u64;

        // Estimate transaction size (will be refined later)
        let mut estimated_size = 10; // Base transaction size

        for utxo in utxos {
            selected_utxos.push((*utxo).clone());
            total_input_value += utxo.amount;
            estimated_size += 180; // Approximate input size

            // Calculate fee based on current size
            let fee = fee_rate * estimated_size;
            let total_needed = target_value + fee;

            if total_input_value >= total_needed {
                // Check if we need change
                let change_amount = total_input_value - total_needed;
                
                let (change_output, final_fee) = if change_amount >= self.dust_threshold {
                    estimated_size += 34; // Add output size
                    let final_fee = fee_rate * estimated_size;
                    let final_change = total_input_value - target_value - final_fee;
                    
                    if final_change >= self.dust_threshold {
                        (Some(TransactionOutput::new(change_address.to_string(), final_change)), final_fee)
                    } else {
                        // Change is dust, add it to fee
                        (None, fee + final_change)
                    }
                } else {
                    // No change needed, add to fee
                    (None, fee + change_amount)
                };

                return Ok(CoinSelection {
                    selected_utxos,
                    total_input_value,
                    change_amount: change_output.as_ref().map_or(0, |o| o.amount),
                    fee: final_fee,
                    change_output,
                });
            }
        }

        Err(ZarzaError::InsufficientFunds)
    }

    fn select_coins_knapsack(
        &self,
        utxos: &[&UTXO],
        target_value: u64,
        fee_rate: u64,
        change_address: &str,
    ) -> Result<CoinSelection> {
        // Simplified knapsack implementation
        // In a real implementation, this would use dynamic programming
        // to find the optimal combination of UTXOs
        
        // For now, fall back to greedy selection
        self.select_coins_greedy(utxos, target_value, fee_rate, change_address)
    }

    fn build_inputs(&self, selected_utxos: &[UTXO]) -> Vec<TransactionInput> {
        selected_utxos
            .iter()
            .map(|utxo| TransactionInput::new(
                utxo.tx_id.clone(),
                utxo.output_index,
                String::new(), // Will be filled during signing
                String::new(), // Will be filled during signing
            ))
            .collect()
    }

    fn subtract_fee_from_outputs(
        &self,
        outputs: &mut [TransactionOutput],
        indices: &[usize],
        fee: u64,
    ) -> Result<()> {
        if indices.is_empty() {
            return Ok(());
        }

        let fee_per_output = fee / indices.len() as u64;
        let remainder = fee % indices.len() as u64;

        for (i, &index) in indices.iter().enumerate() {
            if index >= outputs.len() {
                return Err(ZarzaError::InvalidTransaction("Invalid output index for fee subtraction".to_string()));
            }

            let fee_to_subtract = fee_per_output + if i == 0 { remainder } else { 0 };
            
            if outputs[index].amount <= fee_to_subtract {
                return Err(ZarzaError::InvalidTransaction("Cannot subtract fee: output too small".to_string()));
            }

            outputs[index].amount -= fee_to_subtract;

            // Check for dust
            if outputs[index].amount < self.dust_threshold {
                return Err(ZarzaError::InvalidTransaction("Fee subtraction would create dust output".to_string()));
            }
        }

        Ok(())
    }

    pub fn estimate_fee(&self, input_count: usize, output_count: usize, fee_rate: Option<u64>) -> u64 {
        let rate = fee_rate.unwrap_or(self.fee_rate);
        let estimated_size = self.estimate_transaction_size(input_count, output_count);
        rate * estimated_size as u64
    }

    fn estimate_transaction_size(&self, input_count: usize, output_count: usize) -> usize {
        // Rough estimation:
        // - Base transaction: 10 bytes
        // - Each input: ~180 bytes (varies with script type)
        // - Each output: ~34 bytes
        10 + (input_count * 180) + (output_count * 34)
    }

    pub fn create_simple_send(
        &self,
        to_address: &str,
        amount: u64,
        available_utxos: &[UTXO],
        change_address: &str,
        fee_rate: Option<u64>,
    ) -> Result<Transaction> {
        let request = TransactionRequest {
            outputs: vec![TransactionOutput::new(to_address.to_string(), amount)],
            fee_rate,
            subtract_fee_from_outputs: vec![],
            lock_time: None,
            replace_by_fee: false,
        };

        self.build_transaction(&request, available_utxos, change_address)
    }

    pub fn create_multi_send(
        &self,
        recipients: &[(String, u64)], // (address, amount) pairs
        available_utxos: &[UTXO],
        change_address: &str,
        fee_rate: Option<u64>,
    ) -> Result<Transaction> {
        let outputs = recipients
            .iter()
            .map(|(addr, amount)| TransactionOutput::new(addr.clone(), *amount))
            .collect();

        let request = TransactionRequest {
            outputs,
            fee_rate,
            subtract_fee_from_outputs: vec![],
            lock_time: None,
            replace_by_fee: false,
        };

        self.build_transaction(&request, available_utxos, change_address)
    }

    pub fn create_sweep_transaction(
        &self,
        to_address: &str,
        available_utxos: &[UTXO],
        fee_rate: Option<u64>,
    ) -> Result<Transaction> {
        let total_value: u64 = available_utxos
            .iter()
            .filter(|utxo| !utxo.is_spent)
            .map(|utxo| utxo.amount)
            .sum();

        if total_value == 0 {
            return Err(ZarzaError::InsufficientFunds);
        }

        let request = TransactionRequest {
            outputs: vec![TransactionOutput::new(to_address.to_string(), total_value)],
            fee_rate,
            subtract_fee_from_outputs: vec![0], // Subtract fee from the only output
            lock_time: None,
            replace_by_fee: false,
        };

        self.build_transaction(&request, available_utxos, to_address)
    }
}

impl Default for TransactionBuilder {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_transaction_builder_creation() {
        let builder = TransactionBuilder::new();
        assert_eq!(builder.fee_rate, 10);
        assert_eq!(builder.dust_threshold, 546);
    }

    #[test]
    fn test_fee_estimation() {
        let builder = TransactionBuilder::new();
        let fee = builder.estimate_fee(2, 2, Some(20));
        
        // 2 inputs * 180 + 2 outputs * 34 + 10 base = 438 bytes
        // 438 * 20 = 8760 satoshis
        assert_eq!(fee, 8760);
    }

    #[test]
    fn test_simple_send_creation() {
        let builder = TransactionBuilder::new();
        let utxos = vec![
            UTXO::new("tx1".to_string(), 0, "addr1".to_string(), 100000),
            UTXO::new("tx2".to_string(), 0, "addr1".to_string(), 50000),
        ];

        let result = builder.create_simple_send(
            "recipient_addr",
            75000,
            &utxos,
            "change_addr",
            Some(10),
        );

        assert!(result.is_ok());
        let tx = result.unwrap();
        assert_eq!(tx.outputs.len(), 2); // recipient + change
        assert_eq!(tx.outputs[0].amount, 75000);
    }
}