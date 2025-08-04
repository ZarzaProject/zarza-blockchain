use ed25519_dalek::{Keypair, PublicKey, SecretKey, Signature, Signer, Verifier};
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use hex;
use crate::error::{Result, ZarzaError};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZarzaKeypair {
    pub public_key: String,
    pub secret_key: String,
}

impl ZarzaKeypair {
    pub fn generate() -> Self {
        let mut csprng = OsRng {};
        let keypair = Keypair::generate(&mut csprng);
        
        Self {
            public_key: hex::encode(keypair.public.as_bytes()),
            secret_key: hex::encode(keypair.secret.as_bytes()),
        }
    }

    pub fn from_secret_key(secret_key: &str) -> Result<Self> {
        let secret_bytes = hex::decode(secret_key)
            .map_err(|e| ZarzaError::InvalidSignature)?;
        
        let secret = SecretKey::from_bytes(&secret_bytes)
            .map_err(|e| ZarzaError::InvalidSignature)?;
        
        let public = PublicKey::from(&secret);
        
        Ok(Self {
            public_key: hex::encode(public.as_bytes()),
            secret_key: secret_key.to_string(),
        })
    }

    pub fn sign(&self, message: &[u8]) -> Result<String> {
        let secret_bytes = hex::decode(&self.secret_key)
            .map_err(|e| ZarzaError::InvalidSignature)?;
        
        let secret = SecretKey::from_bytes(&secret_bytes)
            .map_err(|e| ZarzaError::InvalidSignature)?;
        
        let public_bytes = hex::decode(&self.public_key)
            .map_err(|e| ZarzaError::InvalidSignature)?;
        
        let public = PublicKey::from_bytes(&public_bytes)
            .map_err(|e| ZarzaError::InvalidSignature)?;
        
        let keypair = Keypair { secret, public };
        let signature = keypair.sign(message);
        
        Ok(hex::encode(signature.to_bytes()))
    }

    pub fn get_address(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(hex::decode(&self.public_key).unwrap());
        let hash = hasher.finalize();
        
        // Add version byte and checksum
        let mut address_bytes = vec![0x1A]; // Zarza version byte
        address_bytes.extend_from_slice(&hash[..20]);
        
        // Calculate checksum
        let mut checksum_hasher = Sha256::new();
        checksum_hasher.update(&address_bytes);
        let checksum = checksum_hasher.finalize();
        address_bytes.extend_from_slice(&checksum[..4]);
        
        base58::encode(&address_bytes)
    }
}

pub fn verify_signature(public_key: &str, message: &[u8], signature: &str) -> Result<bool> {
    let public_bytes = hex::decode(public_key)
        .map_err(|e| ZarzaError::InvalidSignature)?;
    
    let public = PublicKey::from_bytes(&public_bytes)
        .map_err(|e| ZarzaError::InvalidSignature)?;
    
    let signature_bytes = hex::decode(signature)
        .map_err(|e| ZarzaError::InvalidSignature)?;
    
    let signature = Signature::from_bytes(&signature_bytes)
        .map_err(|e| ZarzaError::InvalidSignature)?;
    
    Ok(public.verify(message, &signature).is_ok())
}

pub fn hash_data(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

pub fn double_sha256(data: &[u8]) -> String {
    let first_hash = hash_data(data);
    hash_data(first_hash.as_bytes())
}

pub fn validate_address(address: &str) -> bool {
    if let Ok(decoded) = base58::decode(address) {
        if decoded.len() != 25 {
            return false;
        }
        
        // Check version byte
        if decoded[0] != 0x1A {
            return false;
        }
        
        // Verify checksum
        let mut checksum_hasher = Sha256::new();
        checksum_hasher.update(&decoded[..21]);
        let expected_checksum = checksum_hasher.finalize();
        
        decoded[21..25] == expected_checksum[..4]
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_keypair_generation() {
        let keypair = ZarzaKeypair::generate();
        assert!(!keypair.public_key.is_empty());
        assert!(!keypair.secret_key.is_empty());
    }

    #[test]
    fn test_signing_and_verification() {
        let keypair = ZarzaKeypair::generate();
        let message = b"Hello, Zarza!";
        
        let signature = keypair.sign(message).unwrap();
        let is_valid = verify_signature(&keypair.public_key, message, &signature).unwrap();
        
        assert!(is_valid);
    }

    #[test]
    fn test_address_generation() {
        let keypair = ZarzaKeypair::generate();
        let address = keypair.get_address();
        
        assert!(validate_address(&address));
    }
}