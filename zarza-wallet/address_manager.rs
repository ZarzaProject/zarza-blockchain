use std::collections::{HashMap, HashSet};
use std::path::Path;
use serde::{Deserialize, Serialize};
use tokio::fs;

use zarza_core::error::{Result, ZarzaError};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddressData {
    pub address: String,
    pub label: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub is_change: bool,
    pub derivation_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddressManagerData {
    pub addresses: HashMap<String, AddressData>,
    pub primary_address: Option<String>,
    pub next_change_index: u32,
    pub next_receive_index: u32,
}

pub struct AddressManager {
    data: AddressManagerData,
}

impl AddressManager {
    pub fn new() -> Self {
        Self {
            data: AddressManagerData {
                addresses: HashMap::new(),
                primary_address: None,
                next_change_index: 0,
                next_receive_index: 0,
            },
        }
    }

    pub async fn load(wallet_dir: &Path) -> Result<Self> {
        let address_file = wallet_dir.join("addresses.json");
        
        if !address_file.exists() {
            return Ok(Self::new());
        }

        let content = fs::read_to_string(&address_file).await
            .map_err(|e| ZarzaError::StorageError(format!("Failed to read addresses: {}", e)))?;

        let data: AddressManagerData = serde_json::from_str(&content)
            .map_err(|e| ZarzaError::SerializationError(e.to_string()))?;

        Ok(Self { data })
    }

    pub async fn save(&self, wallet_dir: &Path) -> Result<()> {
        let address_file = wallet_dir.join("addresses.json");
        
        let content = serde_json::to_string_pretty(&self.data)
            .map_err(|e| ZarzaError::SerializationError(e.to_string()))?;

        fs::write(&address_file, content).await
            .map_err(|e| ZarzaError::StorageError(format!("Failed to save addresses: {}", e)))?;

        Ok(())
    }

    pub fn add_address(&mut self, address: String) {
        self.add_address_with_label(address, None, false);
    }

    pub fn add_address_with_label(&mut self, address: String, label: Option<String>, is_change: bool) {
        let address_data = AddressData {
            address: address.clone(),
            label,
            created_at: chrono::Utc::now(),
            is_change,
            derivation_path: None, // Would be set for HD wallets
        };

        // Set as primary if it's the first address
        if self.data.primary_address.is_none() && !is_change {
            self.data.primary_address = Some(address.clone());
        }

        self.data.addresses.insert(address, address_data);

        if is_change {
            self.data.next_change_index += 1;
        } else {
            self.data.next_receive_index += 1;
        }
    }

    pub fn get_primary_address(&self) -> Option<String> {
        self.data.primary_address.clone()
    }

    pub fn set_primary_address(&mut self, address: &str) -> Result<()> {
        if !self.data.addresses.contains_key(address) {
            return Err(ZarzaError::InvalidTransaction("Address not found in wallet".to_string()));
        }

        self.data.primary_address = Some(address.to_string());
        Ok(())
    }

    pub fn get_all_addresses(&self) -> Vec<String> {
        self.data.addresses.keys().cloned().collect()
    }

    pub fn get_receive_addresses(&self) -> Vec<String> {
        self.data.addresses
            .values()
            .filter(|addr_data| !addr_data.is_change)
            .map(|addr_data| addr_data.address.clone())
            .collect()
    }

    pub fn get_change_addresses(&self) -> Vec<String> {
        self.data.addresses
            .values()
            .filter(|addr_data| addr_data.is_change)
            .map(|addr_data| addr_data.address.clone())
            .collect()
    }

    pub fn owns_address(&self, address: &str) -> bool {
        self.data.addresses.contains_key(address)
    }

    pub fn get_address_label(&self, address: &str) -> Option<String> {
        self.data.addresses.get(address)?.label.clone()
    }

    pub fn set_address_label(&mut self, address: &str, label: String) -> Result<()> {
        let address_data = self.data.addresses.get_mut(address)
            .ok_or(ZarzaError::InvalidTransaction("Address not found".to_string()))?;

        address_data.label = Some(label);
        Ok(())
    }

    pub fn remove_address_label(&mut self, address: &str) -> Result<()> {
        let address_data = self.data.addresses.get_mut(address)
            .ok_or(ZarzaError::InvalidTransaction("Address not found".to_string()))?;

        address_data.label = None;
        Ok(())
    }

    pub fn get_address_count(&self) -> usize {
        self.data.addresses.len()
    }

    pub fn get_receive_address_count(&self) -> usize {
        self.data.addresses.values()
            .filter(|addr_data| !addr_data.is_change)
            .count()
    }

    pub fn get_change_address_count(&self) -> usize {
        self.data.addresses.values()
            .filter(|addr_data| addr_data.is_change)
            .count()
    }

    pub fn get_address_info(&self, address: &str) -> Option<&AddressData> {
        self.data.addresses.get(address)
    }

    pub fn get_next_change_address(&self) -> Option<String> {
        // In a real HD wallet implementation, this would generate the next change address
        // For now, we'll return the first change address or None
        self.get_change_addresses().first().cloned()
    }

    pub fn get_unused_address(&self) -> Option<String> {
        // In a real implementation, this would track which addresses have been used
        // For now, we'll return the primary address
        self.get_primary_address()
    }

    pub fn mark_address_as_used(&mut self, _address: &str) {
        // In a real implementation, this would mark the address as used
        // and potentially generate a new unused address
    }

    pub fn get_addresses_by_label(&self, label: &str) -> Vec<String> {
        self.data.addresses
            .values()
            .filter(|addr_data| {
                addr_data.label.as_ref().map_or(false, |l| l == label)
            })
            .map(|addr_data| addr_data.address.clone())
            .collect()
    }

    pub fn get_all_labels(&self) -> HashSet<String> {
        self.data.addresses
            .values()
            .filter_map(|addr_data| addr_data.label.clone())
            .collect()
    }

    pub fn remove_address(&mut self, address: &str) -> Result<()> {
        if !self.data.addresses.contains_key(address) {
            return Err(ZarzaError::InvalidTransaction("Address not found".to_string()));
        }

        // Don't allow removing the primary address if it's the only one
        if self.data.primary_address.as_ref() == Some(address) && self.data.addresses.len() == 1 {
            return Err(ZarzaError::InvalidTransaction("Cannot remove the only address".to_string()));
        }

        self.data.addresses.remove(address);

        // If we removed the primary address, set a new one
        if self.data.primary_address.as_ref() == Some(address) {
            self.data.primary_address = self.get_receive_addresses().first().cloned();
        }

        Ok(())
    }

    pub fn export_addresses(&self) -> Vec<(String, Option<String>)> {
        self.data.addresses
            .values()
            .map(|addr_data| (addr_data.address.clone(), addr_data.label.clone()))
            .collect()
    }

    pub fn import_addresses(&mut self, addresses: Vec<(String, Option<String>)>) {
        for (address, label) in addresses {
            self.add_address_with_label(address, label, false);
        }
    }
}

impl Default for AddressManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_address_manager_creation() {
        let manager = AddressManager::new();
        assert_eq!(manager.get_address_count(), 0);
        assert!(manager.get_primary_address().is_none());
    }

    #[test]
    fn test_add_address() {
        let mut manager = AddressManager::new();
        let address = "zarza1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq".to_string();
        
        manager.add_address(address.clone());
        
        assert_eq!(manager.get_address_count(), 1);
        assert_eq!(manager.get_primary_address(), Some(address.clone()));
        assert!(manager.owns_address(&address));
    }

    #[test]
    fn test_address_labels() {
        let mut manager = AddressManager::new();
        let address = "zarza1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq".to_string();
        let label = "My Address".to_string();
        
        manager.add_address_with_label(address.clone(), Some(label.clone()), false);
        
        assert_eq!(manager.get_address_label(&address), Some(label.clone()));
        
        let addresses_with_label = manager.get_addresses_by_label(&label);
        assert_eq!(addresses_with_label.len(), 1);
        assert_eq!(addresses_with_label[0], address);
    }

    #[test]
    fn test_change_addresses() {
        let mut manager = AddressManager::new();
        let receive_addr = "zarza1receive".to_string();
        let change_addr = "zarza1change".to_string();
        
        manager.add_address_with_label(receive_addr.clone(), None, false);
        manager.add_address_with_label(change_addr.clone(), None, true);
        
        assert_eq!(manager.get_receive_address_count(), 1);
        assert_eq!(manager.get_change_address_count(), 1);
        
        let receive_addresses = manager.get_receive_addresses();
        let change_addresses = manager.get_change_addresses();
        
        assert!(receive_addresses.contains(&receive_addr));
        assert!(change_addresses.contains(&change_addr));
    }

    #[tokio::test]
    async fn test_save_and_load() {
        let temp_dir = TempDir::new().unwrap();
        let address = "zarza1test".to_string();
        
        // Create and save
        {
            let mut manager = AddressManager::new();
            manager.add_address(address.clone());
            manager.save(temp_dir.path()).await.unwrap();
        }
        
        // Load and verify
        {
            let manager = AddressManager::load(temp_dir.path()).await.unwrap();
            assert_eq!(manager.get_address_count(), 1);
            assert!(manager.owns_address(&address));
        }
    }
}