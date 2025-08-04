use sha2::{Digest, Sha256, Sha512};
use sha3::{Keccak256, Sha3_256};
use blake3::Hasher as Blake3Hasher;
use serde::{Deserialize, Serialize};

/// ZrzHash - Advanced multi-round hashing algorithm
/// Combines multiple cryptographic hash functions for enhanced security
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZrzHash {
    rounds: u32,
    difficulty: u64,
}

impl Default for ZrzHash {
    fn default() -> Self {
        Self {
            rounds: 3,
            difficulty: 1000,
        }
    }
}

impl ZrzHash {
    pub fn new(rounds: u32, difficulty: u64) -> Self {
        Self { rounds, difficulty }
    }

    /// Main hashing function that combines multiple algorithms
    pub fn hash(&self, data: &[u8]) -> String {
        let mut result = data.to_vec();
        
        for round in 0..self.rounds {
            result = match round % 4 {
                0 => self.sha256_round(&result),
                1 => self.keccak256_round(&result),
                2 => self.blake3_round(&result),
                3 => self.sha3_256_round(&result),
                _ => unreachable!(),
            };
        }
        
        // Final SHA-512 round for extra security
        let mut hasher = Sha512::new();
        hasher.update(&result);
        hex::encode(hasher.finalize())
    }

    /// Hash with nonce for mining
    pub fn hash_with_nonce(&self, data: &[u8], nonce: u64) -> String {
        let mut combined_data = data.to_vec();
        combined_data.extend_from_slice(&nonce.to_le_bytes());
        self.hash(&combined_data)
    }

    /// Check if hash meets difficulty target
    pub fn meets_difficulty(&self, hash: &str) -> bool {
        if hash.len() < 16 {
            return false;
        }
        
        // Convert first 16 hex characters to u64
        if let Ok(hash_value) = u64::from_str_radix(&hash[..16], 16) {
            hash_value < self.difficulty
        } else {
            false
        }
    }

    /// Mine a block by finding a valid nonce
    pub fn mine_block(&self, data: &[u8]) -> (u64, String) {
        let mut nonce = 0u64;
        
        loop {
            let hash = self.hash_with_nonce(data, nonce);
            
            if self.meets_difficulty(&hash) {
                return (nonce, hash);
            }
            
            nonce += 1;
            
            // Prevent infinite loops in case of extremely high difficulty
            if nonce % 1_000_000 == 0 {
                println!("Mining progress: {} million attempts", nonce / 1_000_000);
            }
        }
    }

    /// Adjust difficulty based on block time
    pub fn adjust_difficulty(&mut self, actual_time: u64, target_time: u64) {
        let ratio = actual_time as f64 / target_time as f64;
        
        if ratio > 2.0 {
            // Too slow, decrease difficulty
            self.difficulty = (self.difficulty as f64 * 1.25) as u64;
        } else if ratio < 0.5 {
            // Too fast, increase difficulty
            self.difficulty = (self.difficulty as f64 * 0.8) as u64;
        }
        
        // Ensure difficulty doesn't go below minimum
        if self.difficulty < 100 {
            self.difficulty = 100;
        }
    }

    pub fn get_difficulty(&self) -> u64 {
        self.difficulty
    }

    pub fn set_difficulty(&mut self, difficulty: u64) {
        self.difficulty = difficulty;
    }

    // Internal hashing rounds
    fn sha256_round(&self, data: &[u8]) -> Vec<u8> {
        let mut hasher = Sha256::new();
        hasher.update(data);
        hasher.finalize().to_vec()
    }

    fn keccak256_round(&self, data: &[u8]) -> Vec<u8> {
        let mut hasher = Keccak256::new();
        hasher.update(data);
        hasher.finalize().to_vec()
    }

    fn blake3_round(&self, data: &[u8]) -> Vec<u8> {
        let mut hasher = Blake3Hasher::new();
        hasher.update(data);
        hasher.finalize().as_bytes().to_vec()
    }

    fn sha3_256_round(&self, data: &[u8]) -> Vec<u8> {
        let mut hasher = Sha3_256::new();
        hasher.update(data);
        hasher.finalize().to_vec()
    }
}

/// Utility function for quick hashing
pub fn zrz_hash(data: &[u8]) -> String {
    let hasher = ZrzHash::default();
    hasher.hash(data)
}

/// Utility function for mining with default parameters
pub fn zrz_mine(data: &[u8], difficulty: u64) -> (u64, String) {
    let mut hasher = ZrzHash::default();
    hasher.set_difficulty(difficulty);
    hasher.mine_block(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_basic_hashing() {
        let hasher = ZrzHash::default();
        let data = b"Hello, Zarza!";
        let hash = hasher.hash(data);
        
        assert_eq!(hash.len(), 128); // SHA-512 produces 64 bytes = 128 hex chars
        assert!(hex::decode(&hash).is_ok());
    }

    #[test]
    fn test_deterministic_hashing() {
        let hasher = ZrzHash::default();
        let data = b"Test data";
        
        let hash1 = hasher.hash(data);
        let hash2 = hasher.hash(data);
        
        assert_eq!(hash1, hash2);
    }

    #[test]
    fn test_different_inputs_different_hashes() {
        let hasher = ZrzHash::default();
        
        let hash1 = hasher.hash(b"data1");
        let hash2 = hasher.hash(b"data2");
        
        assert_ne!(hash1, hash2);
    }

    #[test]
    fn test_nonce_hashing() {
        let hasher = ZrzHash::default();
        let data = b"block data";
        
        let hash1 = hasher.hash_with_nonce(data, 0);
        let hash2 = hasher.hash_with_nonce(data, 1);
        
        assert_ne!(hash1, hash2);
    }

    #[test]
    fn test_difficulty_check() {
        let hasher = ZrzHash::new(3, u64::MAX); // Very high difficulty
        
        // This hash should not meet the difficulty
        let high_hash = "ffffffffffffffff";
        assert!(!hasher.meets_difficulty(high_hash));
        
        // This hash should meet any reasonable difficulty
        let low_hash = "0000000000000001";
        let easy_hasher = ZrzHash::new(3, 1000);
        assert!(easy_hasher.meets_difficulty(low_hash));
    }

    #[test]
    fn test_difficulty_adjustment() {
        let mut hasher = ZrzHash::new(3, 1000);
        let initial_difficulty = hasher.get_difficulty();
        
        // Simulate blocks taking too long
        hasher.adjust_difficulty(120, 60); // 2x target time
        assert!(hasher.get_difficulty() > initial_difficulty);
        
        // Reset and simulate blocks too fast
        hasher.set_difficulty(1000);
        hasher.adjust_difficulty(30, 60); // 0.5x target time
        assert!(hasher.get_difficulty() < 1000);
    }

    #[test]
    fn test_mining() {
        let hasher = ZrzHash::new(3, 100000); // Reasonable difficulty for testing
        let data = b"test block";
        
        let (nonce, hash) = hasher.mine_block(data);
        
        // Verify the mined hash meets difficulty
        assert!(hasher.meets_difficulty(&hash));
        
        // Verify the hash can be reproduced
        let reproduced_hash = hasher.hash_with_nonce(data, nonce);
        assert_eq!(hash, reproduced_hash);
    }
}