use std::collections::HashMap;
use std::path::Path;
use serde::{Deserialize, Serialize};
use tokio::fs;
use aes_gcm::{Aes256Gcm, Key, Nonce, aead::{Aead, NewAead}};
use scrypt::{Scrypt, Params};
use rand::{RngCore, thread_rng};

use zarza_core::crypto::ZarzaKeypair;
use zarza_core::error::{Result, ZarzaError};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedKeystore {
    pub version: u32,
    pub encrypted_data: Vec<u8>,
    pub salt: Vec<u8>,
    pub nonce: Vec<u8>,
    pub addresses: Vec<String>, // Store addresses in plaintext for convenience
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeystoreData {
    pub keys: HashMap<String, ZarzaKeypair>, // address -> keypair
    pub metadata: HashMap<String, String>,
}

pub struct Keystore {
    data: KeystoreData,
    encrypted_store: Option<EncryptedKeystore>,
    is_encrypted: bool,
    file_path: Option<std::path::PathBuf>,
}

impl Keystore {
    pub async fn new(wallet_dir: &Path) -> Result<Self> {
        let keystore_path = wallet_dir.join("keystore.json");
        
        Ok(Self {
            data: KeystoreData {
                keys: HashMap::new(),
                metadata: HashMap::new(),
            },
            encrypted_store: None,
            is_encrypted: false,
            file_path: Some(keystore_path),
        })
    }

    pub async fn load(wallet_dir: &Path) -> Result<Self> {
        let keystore_path = wallet_dir.join("keystore.json");
        
        if !keystore_path.exists() {
            return Self::new(wallet_dir).await;
        }

        let content = fs::read_to_string(&keystore_path).await
            .map_err(|e| ZarzaError::StorageError(format!("Failed to read keystore: {}", e)))?;

        // Try to parse as encrypted keystore first
        if let Ok(encrypted_store) = serde_json::from_str::<EncryptedKeystore>(&content) {
            return Ok(Self {
                data: KeystoreData {
                    keys: HashMap::new(),
                    metadata: HashMap::new(),
                },
                encrypted_store: Some(encrypted_store),
                is_encrypted: true,
                file_path: Some(keystore_path),
            });
        }

        // Try to parse as unencrypted keystore
        let data: KeystoreData = serde_json::from_str(&content)
            .map_err(|e| ZarzaError::SerializationError(format!("Failed to parse keystore: {}", e)))?;

        Ok(Self {
            data,
            encrypted_store: None,
            is_encrypted: false,
            file_path: Some(keystore_path),
        })
    }

    pub async fn add_key(&mut self, address: &str, keypair: ZarzaKeypair) -> Result<()> {
        if self.is_encrypted {
            return Err(ZarzaError::StorageError("Cannot add key to encrypted keystore. Decrypt first.".to_string()));
        }

        self.data.keys.insert(address.to_string(), keypair);
        Ok(())
    }

    pub async fn get_key(&self, address: &str) -> Result<ZarzaKeypair> {
        if self.is_encrypted {
            return Err(ZarzaError::StorageError("Keystore is encrypted. Decrypt first.".to_string()));
        }

        self.data.keys.get(address)
            .cloned()
            .ok_or(ZarzaError::StorageError(format!("Key not found for address: {}", address)))
    }

    pub fn get_addresses(&self) -> Vec<String> {
        if self.is_encrypted {
            if let Some(ref encrypted_store) = self.encrypted_store {
                return encrypted_store.addresses.clone();
            }
            return Vec::new();
        }

        self.data.keys.keys().cloned().collect()
    }

    pub fn is_encrypted(&self) -> bool {
        self.is_encrypted
    }

    pub async fn encrypt(&mut self, password: &str) -> Result<()> {
        if self.is_encrypted {
            return Err(ZarzaError::StorageError("Keystore is already encrypted".to_string()));
        }

        // Generate salt and nonce
        let mut salt = [0u8; 32];
        let mut nonce_bytes = [0u8; 12];
        thread_rng().fill_bytes(&mut salt);
        thread_rng().fill_bytes(&mut nonce_bytes);

        // Derive key from password
        let params = Params::new(14, 8, 1).unwrap(); // Standard scrypt parameters
        let mut key_bytes = [0u8; 32];
        scrypt::scrypt(password.as_bytes(), &salt, &params, &mut key_bytes)
            .map_err(|e| ZarzaError::StorageError(format!("Key derivation failed: {}", e)))?;

        // Encrypt the keystore data
        let key = Key::from_slice(&key_bytes);
        let cipher = Aes256Gcm::new(key);
        let nonce = Nonce::from_slice(&nonce_bytes);

        let plaintext = serde_json::to_vec(&self.data)
            .map_err(|e| ZarzaError::SerializationError(e.to_string()))?;

        let encrypted_data = cipher.encrypt(nonce, plaintext.as_ref())
            .map_err(|e| ZarzaError::StorageError(format!("Encryption failed: {}", e)))?;

        // Store addresses in plaintext for convenience
        let addresses = self.data.keys.keys().cloned().collect();

        self.encrypted_store = Some(EncryptedKeystore {
            version: 1,
            encrypted_data,
            salt: salt.to_vec(),
            nonce: nonce_bytes.to_vec(),
            addresses,
        });

        // Clear unencrypted data
        self.data.keys.clear();
        self.is_encrypted = true;

        Ok(())
    }

    pub async fn decrypt(&mut self, password: &str) -> Result<()> {
        if !self.is_encrypted {
            return Err(ZarzaError::StorageError("Keystore is not encrypted".to_string()));
        }

        let encrypted_store = self.encrypted_store.as_ref()
            .ok_or(ZarzaError::StorageError("No encrypted data found".to_string()))?;

        // Derive key from password
        let params = Params::new(14, 8, 1).unwrap();
        let mut key_bytes = [0u8; 32];
        scrypt::scrypt(password.as_bytes(), &encrypted_store.salt, &params, &mut key_bytes)
            .map_err(|e| ZarzaError::StorageError(format!("Key derivation failed: {}", e)))?;

        // Decrypt the data
        let key = Key::from_slice(&key_bytes);
        let cipher = Aes256Gcm::new(key);
        let nonce = Nonce::from_slice(&encrypted_store.nonce);

        let decrypted_data = cipher.decrypt(nonce, encrypted_store.encrypted_data.as_ref())
            .map_err(|_| ZarzaError::StorageError("Decryption failed. Invalid password?".to_string()))?;

        // Parse decrypted data
        let data: KeystoreData = serde_json::from_slice(&decrypted_data)
            .map_err(|e| ZarzaError::SerializationError(e.to_string()))?;

        self.data = data;
        self.is_encrypted = false;
        self.encrypted_store = None;

        Ok(())
    }

    pub async fn change_password(&mut self, old_password: &str, new_password: &str) -> Result<()> {
        if !self.is_encrypted {
            return Err(ZarzaError::StorageError("Keystore is not encrypted".to_string()));
        }

        // Decrypt with old password
        self.decrypt(old_password).await?;
        
        // Re-encrypt with new password
        self.encrypt(new_password).await?;

        Ok(())
    }

    pub async fn save(&self, wallet_dir: &Path) -> Result<()> {
        let keystore_path = wallet_dir.join("keystore.json");

        let content = if self.is_encrypted {
            if let Some(ref encrypted_store) = self.encrypted_store {
                serde_json::to_string_pretty(encrypted_store)?
            } else {
                return Err(ZarzaError::StorageError("No encrypted data to save".to_string()));
            }
        } else {
            serde_json::to_string_pretty(&self.data)?
        };

        fs::write(&keystore_path, content).await
            .map_err(|e| ZarzaError::StorageError(format!("Failed to save keystore: {}", e)))?;

        Ok(())
    }

    pub fn has_key(&self, address: &str) -> bool {
        if self.is_encrypted {
            if let Some(ref encrypted_store) = self.encrypted_store {
                return encrypted_store.addresses.contains(&address.to_string());
            }
            return false;
        }

        self.data.keys.contains_key(address)
    }

    pub fn key_count(&self) -> usize {
        if self.is_encrypted {
            if let Some(ref encrypted_store) = self.encrypted_store {
                return encrypted_store.addresses.len();
            }
            return 0;
        }

        self.data.keys.len()
    }

    pub async fn remove_key(&mut self, address: &str) -> Result<()> {
        if self.is_encrypted {
            return Err(ZarzaError::StorageError("Cannot remove key from encrypted keystore. Decrypt first.".to_string()));
        }

        self.data.keys.remove(address);
        Ok(())
    }

    pub fn set_metadata(&mut self, key: &str, value: &str) -> Result<()> {
        if self.is_encrypted {
            return Err(ZarzaError::StorageError("Cannot set metadata on encrypted keystore. Decrypt first.".to_string()));
        }

        self.data.metadata.insert(key.to_string(), value.to_string());
        Ok(())
    }

    pub fn get_metadata(&self, key: &str) -> Option<String> {
        if self.is_encrypted {
            return None;
        }

        self.data.metadata.get(key).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;
    use zarza_core::crypto::ZarzaKeypair;

    #[tokio::test]
    async fn test_keystore_creation() {
        let temp_dir = TempDir::new().unwrap();
        let keystore = Keystore::new(temp_dir.path()).await.unwrap();
        
        assert!(!keystore.is_encrypted());
        assert_eq!(keystore.key_count(), 0);
    }

    #[tokio::test]
    async fn test_add_and_get_key() {
        let temp_dir = TempDir::new().unwrap();
        let mut keystore = Keystore::new(temp_dir.path()).await.unwrap();
        
        let keypair = ZarzaKeypair::generate();
        let address = keypair.get_address();
        
        keystore.add_key(&address, keypair.clone()).await.unwrap();
        
        let retrieved_keypair = keystore.get_key(&address).await.unwrap();
        assert_eq!(keypair.public_key, retrieved_keypair.public_key);
    }

    #[tokio::test]
    async fn test_encryption_decryption() {
        let temp_dir = TempDir::new().unwrap();
        let mut keystore = Keystore::new(temp_dir.path()).await.unwrap();
        
        let keypair = ZarzaKeypair::generate();
        let address = keypair.get_address();
        keystore.add_key(&address, keypair.clone()).await.unwrap();
        
        let password = "test_password";
        
        // Encrypt
        keystore.encrypt(password).await.unwrap();
        assert!(keystore.is_encrypted());
        
        // Try to get key while encrypted (should fail)
        assert!(keystore.get_key(&address).await.is_err());
        
        // Decrypt
        keystore.decrypt(password).await.unwrap();
        assert!(!keystore.is_encrypted());
        
        // Should be able to get key again
        let retrieved_keypair = keystore.get_key(&address).await.unwrap();
        assert_eq!(keypair.public_key, retrieved_keypair.public_key);
    }

    #[tokio::test]
    async fn test_save_and_load() {
        let temp_dir = TempDir::new().unwrap();
        
        // Create and save keystore
        {
            let mut keystore = Keystore::new(temp_dir.path()).await.unwrap();
            let keypair = ZarzaKeypair::generate();
            let address = keypair.get_address();
            
            keystore.add_key(&address, keypair).await.unwrap();
            keystore.save(temp_dir.path()).await.unwrap();
        }
        
        // Load keystore
        {
            let keystore = Keystore::load(temp_dir.path()).await.unwrap();
            assert_eq!(keystore.key_count(), 1);
        }
    }
}