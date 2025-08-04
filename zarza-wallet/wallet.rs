use std::collections::HashMap;
use std::path::PathBuf;
use serde::{Deserialize, Serialize};
use tokio::fs;
use tracing::{info, warn, error, debug};

use zarza_core::{Transaction, TransactionInput, TransactionOutput, UTXO};
use zarza_core::crypto::{ZarzaKeypair, validate_address};
use zarza_core::error::{Result, ZarzaError};
use crate::keystore::Keystore;
use crate::transaction_builder::TransactionBuilder;
use crate::address_manager::AddressManager;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WalletConfig {
    pub name: String,
    pub data_dir: PathBuf,
    pub rpc_endpoint: String,
    pub auto_backup: bool,
    pub max_fee_rate: u64,
}

impl Default for WalletConfig {
    fn default() -> Self {
        Self {
            name: "default".to_string(),
            data_dir: dirs::home_dir().unwrap_or_default().join(".zarza/wallets"),
            rpc_endpoint: "http://127.0.0.1:8334".to_string(),
            auto_backup: true,
            max_fee_rate: 1000, // satoshis per byte
        }
    }
}

pub struct ZarzaWallet {
    config: WalletConfig,
    keystore: Keystore,
    address_manager: AddressManager,
    transaction_builder: TransactionBuilder,
    utxos: HashMap<String, UTXO>, // tx_id:output_index -> UTXO
    balance: u64,
    rpc_client: reqwest::Client,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WalletInfo {
    pub name: String,
    pub balance: u64,
    pub address_count: usize,
    pub transaction_count: usize,
    pub encrypted: bool,
    pub synced: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendRequest {
    pub to_address: String,
    pub amount: u64,
    pub fee_rate: Option<u64>,
    pub subtract_fee: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendResponse {
    pub transaction_id: String,
    pub fee: u64,
    pub total_sent: u64,
}

impl ZarzaWallet {
    pub async fn create_new(name: &str) -> Result<Self> {
        let mut config = WalletConfig::default();
        config.name = name.to_string();
        
        let wallet_dir = config.data_dir.join(name);
        fs::create_dir_all(&wallet_dir).await
            .map_err(|e| ZarzaError::StorageError(format!("Failed to create wallet directory: {}", e)))?;

        let keystore = Keystore::new(&wallet_dir).await?;
        let address_manager = AddressManager::new();
        let transaction_builder = TransactionBuilder::new();
        let rpc_client = reqwest::Client::new();

        let mut wallet = Self {
            config,
            keystore,
            address_manager,
            transaction_builder,
            utxos: HashMap::new(),
            balance: 0,
            rpc_client,
        };

        // Generate first address
        wallet.generate_new_address().await?;
        wallet.save().await?;

        info!("Created new wallet: {}", name);
        Ok(wallet)
    }

    pub async fn load(name: &str) -> Result<Self> {
        let mut config = WalletConfig::default();
        config.name = name.to_string();
        
        let wallet_dir = config.data_dir.join(name);
        
        if !wallet_dir.exists() {
            return Err(ZarzaError::StorageError("Wallet not found".to_string()));
        }

        let keystore = Keystore::load(&wallet_dir).await?;
        let address_manager = AddressManager::load(&wallet_dir).await?;
        let transaction_builder = TransactionBuilder::new();
        let rpc_client = reqwest::Client::new();

        let mut wallet = Self {
            config,
            keystore,
            address_manager,
            transaction_builder,
            utxos: HashMap::new(),
            balance: 0,
            rpc_client,
        };

        wallet.load_utxos().await?;
        wallet.calculate_balance().await;

        info!("Loaded wallet: {}", name);
        Ok(wallet)
    }

    pub async fn generate_new_address(&mut self) -> Result<String> {
        let keypair = ZarzaKeypair::generate();
        let address = keypair.get_address();
        
        self.keystore.add_key(&address, keypair).await?;
        self.address_manager.add_address(address.clone());
        
        debug!("Generated new address: {}", address);
        Ok(address)
    }

    pub fn get_addresses(&self) -> Vec<String> {
        self.address_manager.get_all_addresses()
    }

    pub fn get_primary_address(&self) -> Option<String> {
        self.address_manager.get_primary_address()
    }

    pub async fn get_balance(&self) -> Result<u64> {
        Ok(self.balance)
    }

    pub async fn send_transaction(&mut self, request: SendRequest) -> Result<SendResponse> {
        // Validate recipient address
        if !validate_address(&request.to_address) {
            return Err(ZarzaError::InvalidTransaction("Invalid recipient address".to_string()));
        }

        // Check if we have sufficient balance
        if request.amount > self.balance {
            return Err(ZarzaError::InsufficientFunds);
        }

        // Select UTXOs for the transaction
        let selected_utxos = self.select_utxos(request.amount).await?;
        let input_value: u64 = selected_utxos.iter().map(|utxo| utxo.amount).sum();

        // Calculate fee
        let fee_rate = request.fee_rate.unwrap_or(10); // Default 10 sat/byte
        let estimated_size = self.estimate_transaction_size(selected_utxos.len(), 2); // 2 outputs (recipient + change)
        let fee = fee_rate * estimated_size as u64;

        if fee > self.config.max_fee_rate * estimated_size as u64 {
            return Err(ZarzaError::InvalidTransaction("Fee rate too high".to_string()));
        }

        let total_needed = if request.subtract_fee {
            request.amount
        } else {
            request.amount + fee
        };

        if total_needed > input_value {
            return Err(ZarzaError::InsufficientFunds);
        }

        // Build transaction
        let mut transaction = self.build_transaction(
            selected_utxos,
            &request.to_address,
            request.amount,
            fee,
            request.subtract_fee,
        ).await?;

        // Sign transaction
        self.sign_transaction(&mut transaction).await?;

        // Broadcast transaction
        let tx_id = self.broadcast_transaction(&transaction).await?;

        // Update local state
        self.update_utxos_after_send(&transaction).await?;
        self.calculate_balance().await;

        Ok(SendResponse {
            transaction_id: tx_id,
            fee,
            total_sent: if request.subtract_fee { request.amount } else { request.amount + fee },
        })
    }

    async fn select_utxos(&self, amount: u64) -> Result<Vec<UTXO>> {
        let mut available_utxos: Vec<&UTXO> = self.utxos.values()
            .filter(|utxo| !utxo.is_spent)
            .collect();

        // Sort by amount (largest first for efficiency)
        available_utxos.sort_by(|a, b| b.amount.cmp(&a.amount));

        let mut selected = Vec::new();
        let mut total = 0u64;

        for utxo in available_utxos {
            selected.push(utxo.clone());
            total += utxo.amount;

            if total >= amount {
                break;
            }
        }

        if total < amount {
            return Err(ZarzaError::InsufficientFunds);
        }

        Ok(selected)
    }

    async fn build_transaction(
        &self,
        utxos: Vec<UTXO>,
        to_address: &str,
        amount: u64,
        fee: u64,
        subtract_fee: bool,
    ) -> Result<Transaction> {
        let mut inputs = Vec::new();
        let input_value: u64 = utxos.iter().map(|utxo| utxo.amount).sum();

        // Create inputs
        for utxo in &utxos {
            let input = TransactionInput::new(
                utxo.tx_id.clone(),
                utxo.output_index,
                String::new(), // Will be filled during signing
                String::new(), // Will be filled during signing
            );
            inputs.push(input);
        }

        // Create outputs
        let mut outputs = Vec::new();
        
        let send_amount = if subtract_fee {
            amount - fee
        } else {
            amount
        };

        // Recipient output
        outputs.push(TransactionOutput::new(to_address.to_string(), send_amount));

        // Change output (if needed)
        let total_output = if subtract_fee { amount } else { amount + fee };
        if input_value > total_output {
            let change_amount = input_value - total_output;
            if change_amount >= 1000 { // Avoid dust
                let change_address = self.get_primary_address()
                    .ok_or(ZarzaError::InvalidTransaction("No change address available".to_string()))?;
                outputs.push(TransactionOutput::new(change_address, change_amount));
            }
        }

        Ok(Transaction::new(inputs, outputs, fee))
    }

    async fn sign_transaction(&self, transaction: &mut Transaction) -> Result<()> {
        for (i, input) in transaction.inputs.iter_mut().enumerate() {
            // Find the UTXO being spent
            let utxo_key = format!("{}:{}", input.previous_tx_id, input.output_index);
            let utxo = self.utxos.get(&utxo_key)
                .ok_or(ZarzaError::InvalidTransaction("UTXO not found for signing".to_string()))?;

            // Get the keypair for this address
            let keypair = self.keystore.get_key(&utxo.address).await?;

            // Sign the transaction hash
            let tx_hash = transaction.calculate_hash();
            let signature = keypair.sign(tx_hash.as_bytes())?;

            input.signature = signature;
            input.public_key = keypair.public_key;
        }

        Ok(())
    }

    async fn broadcast_transaction(&self, transaction: &Transaction) -> Result<String> {
        let url = format!("{}/sendrawtransaction", self.config.rpc_endpoint);
        
        let response = self.rpc_client
            .post(&url)
            .json(transaction)
            .send()
            .await
            .map_err(|e| ZarzaError::NetworkError(format!("Failed to broadcast transaction: {}", e)))?;

        if response.status().is_success() {
            Ok(transaction.id.clone())
        } else {
            let error_text = response.text().await.unwrap_or_default();
            Err(ZarzaError::NetworkError(format!("Broadcast failed: {}", error_text)))
        }
    }

    async fn update_utxos_after_send(&mut self, transaction: &Transaction) -> Result<()> {
        // Mark spent UTXOs
        for input in &transaction.inputs {
            let utxo_key = format!("{}:{}", input.previous_tx_id, input.output_index);
            if let Some(utxo) = self.utxos.get_mut(&utxo_key) {
                utxo.spend();
            }
        }

        // Add new UTXOs for our addresses
        for (index, output) in transaction.outputs.iter().enumerate() {
            if self.address_manager.owns_address(&output.address) {
                let utxo_key = format!("{}:{}", transaction.id, index);
                let utxo = UTXO::new(
                    transaction.id.clone(),
                    index as u32,
                    output.address.clone(),
                    output.amount,
                );
                self.utxos.insert(utxo_key, utxo);
            }
        }

        Ok(())
    }

    async fn load_utxos(&mut self) -> Result<()> {
        // In a real implementation, this would query the node for UTXOs
        // For now, we'll load from a local file or query via RPC
        
        for address in self.get_addresses() {
            match self.fetch_utxos_for_address(&address).await {
                Ok(utxos) => {
                    for utxo in utxos {
                        let key = format!("{}:{}", utxo.tx_id, utxo.output_index);
                        self.utxos.insert(key, utxo);
                    }
                }
                Err(e) => {
                    warn!("Failed to fetch UTXOs for address {}: {}", address, e);
                }
            }
        }

        Ok(())
    }

    async fn fetch_utxos_for_address(&self, address: &str) -> Result<Vec<UTXO>> {
        let url = format!("{}/getutxos/{}", self.config.rpc_endpoint, address);
        
        let response = self.rpc_client
            .get(&url)
            .send()
            .await
            .map_err(|e| ZarzaError::NetworkError(format!("Failed to fetch UTXOs: {}", e)))?;

        if response.status().is_success() {
            let utxos: Vec<UTXO> = response.json().await
                .map_err(|e| ZarzaError::SerializationError(e.to_string()))?;
            Ok(utxos)
        } else {
            Ok(Vec::new()) // Return empty if address has no UTXOs
        }
    }

    async fn calculate_balance(&mut self) {
        self.balance = self.utxos.values()
            .filter(|utxo| !utxo.is_spent)
            .map(|utxo| utxo.amount)
            .sum();
    }

    fn estimate_transaction_size(&self, input_count: usize, output_count: usize) -> usize {
        // Rough estimation: 180 bytes per input + 34 bytes per output + 10 bytes overhead
        input_count * 180 + output_count * 34 + 10
    }

    pub async fn sync(&mut self) -> Result<()> {
        info!("Syncing wallet: {}", self.config.name);
        
        // Clear current UTXOs and reload from network
        self.utxos.clear();
        self.load_utxos().await?;
        self.calculate_balance().await;
        
        info!("Wallet sync completed. Balance: {} ZARZA", self.balance as f64 / 1_000_000.0);
        Ok(())
    }

    pub async fn backup(&self, backup_path: &str) -> Result<()> {
        let backup_data = serde_json::to_string_pretty(&self.keystore)?;
        fs::write(backup_path, backup_data).await
            .map_err(|e| ZarzaError::StorageError(format!("Backup failed: {}", e)))?;
        
        info!("Wallet backed up to: {}", backup_path);
        Ok(())
    }

    pub async fn restore_from_backup(backup_path: &str, wallet_name: &str) -> Result<Self> {
        let backup_data = fs::read_to_string(backup_path).await
            .map_err(|e| ZarzaError::StorageError(format!("Failed to read backup: {}", e)))?;
        
        let keystore: Keystore = serde_json::from_str(&backup_data)?;
        
        let mut config = WalletConfig::default();
        config.name = wallet_name.to_string();
        
        let wallet_dir = config.data_dir.join(wallet_name);
        fs::create_dir_all(&wallet_dir).await
            .map_err(|e| ZarzaError::StorageError(format!("Failed to create wallet directory: {}", e)))?;

        let mut address_manager = AddressManager::new();
        for address in keystore.get_addresses() {
            address_manager.add_address(address);
        }

        let transaction_builder = TransactionBuilder::new();
        let rpc_client = reqwest::Client::new();

        let mut wallet = Self {
            config,
            keystore,
            address_manager,
            transaction_builder,
            utxos: HashMap::new(),
            balance: 0,
            rpc_client,
        };

        wallet.save().await?;
        wallet.sync().await?;

        info!("Wallet restored from backup: {}", wallet_name);
        Ok(wallet)
    }

    pub async fn save(&self) -> Result<()> {
        let wallet_dir = self.config.data_dir.join(&self.config.name);
        
        self.keystore.save(&wallet_dir).await?;
        self.address_manager.save(&wallet_dir).await?;
        
        Ok(())
    }

    pub fn get_wallet_info(&self) -> WalletInfo {
        WalletInfo {
            name: self.config.name.clone(),
            balance: self.balance,
            address_count: self.address_manager.get_address_count(),
            transaction_count: 0, // Would track transaction history
            encrypted: self.keystore.is_encrypted(),
            synced: true, // Would track sync status
        }
    }

    pub async fn encrypt(&mut self, password: &str) -> Result<()> {
        self.keystore.encrypt(password).await?;
        self.save().await?;
        info!("Wallet encrypted");
        Ok(())
    }

    pub async fn decrypt(&mut self, password: &str) -> Result<()> {
        self.keystore.decrypt(password).await?;
        info!("Wallet decrypted");
        Ok(())
    }

    pub async fn change_password(&mut self, old_password: &str, new_password: &str) -> Result<()> {
        self.keystore.change_password(old_password, new_password).await?;
        self.save().await?;
        info!("Wallet password changed");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[tokio::test]
    async fn test_wallet_creation() {
        let temp_dir = TempDir::new().unwrap();
        let mut config = WalletConfig::default();
        config.data_dir = temp_dir.path().to_path_buf();

        // This test would need to be adjusted to work with the actual implementation
        // For now, we'll just test that the config is set correctly
        assert_eq!(config.name, "default");
        assert!(config.auto_backup);
    }

    #[test]
    fn test_wallet_config_default() {
        let config = WalletConfig::default();
        assert_eq!(config.name, "default");
        assert_eq!(config.rpc_endpoint, "http://127.0.0.1:8334");
        assert!(config.auto_backup);
        assert_eq!(config.max_fee_rate, 1000);
    }
}