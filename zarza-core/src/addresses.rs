use crate::{hash_sha3_256, Result, ZarzaError};
use serde::{Deserialize, Serialize};
use std::fmt;

const ADDRESS_VERSION: u8 = 0x1A; // 'Z' for Zarza
const CHECKSUM_LENGTH: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Address(String);

impl Address {
    pub fn from_public_key(public_key: &[u8; 32]) -> Self {
        // Hash the public key
        let hash = hash_sha3_256(public_key);
        
        // Take first 20 bytes of hash
        let mut payload = [0u8; 21];
        payload[0] = ADDRESS_VERSION;
        payload[1..21].copy_from_slice(&hash[..20]);
        
        // Calculate checksum
        let checksum_hash = hash_sha3_256(&payload);
        let checksum = &checksum_hash[..CHECKSUM_LENGTH];
        
        // Combine version + hash + checksum
        let mut full_payload = [0u8; 25];
        full_payload[..21].copy_from_slice(&payload);
        full_payload[21..].copy_from_slice(checksum);
        
        // Encode to base58
        let address_string = bs58::encode(full_payload).into_string();
        Address(address_string)
    }
    
    pub fn from_string(address: &str) -> Result<Self> {
        // Decode from base58
        let decoded = bs58::decode(address)
            .into_vec()
            .map_err(|_| ZarzaError::InvalidAddress)?;
        
        if decoded.len() != 25 {
            return Err(ZarzaError::InvalidAddress);
        }
        
        // Verify version
        if decoded[0] != ADDRESS_VERSION {
            return Err(ZarzaError::InvalidAddress);
        }
        
        // Verify checksum
        let payload = &decoded[..21];
        let checksum = &decoded[21..];
        let expected_checksum = &hash_sha3_256(payload)[..CHECKSUM_LENGTH];
        
        if checksum != expected_checksum {
            return Err(ZarzaError::InvalidAddress);
        }
        
        Ok(Address(address.to_string()))
    }
    
    pub fn as_str(&self) -> &str {
        &self.0
    }
    
    pub fn to_bytes(&self) -> Result<[u8; 20]> {
        let decoded = bs58::decode(&self.0)
            .into_vec()
            .map_err(|_| ZarzaError::InvalidAddress)?;
        
        let mut result = [0u8; 20];
        result.copy_from_slice(&decoded[1..21]);
        Ok(result)
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::str::FromStr for Address {
    type Err = ZarzaError;
    
    fn from_str(s: &str) -> Result<Self> {
        Address::from_string(s)
    }
}

// Add base58 encoding (simple implementation)
mod bs58 {
    const ALPHABET: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    
    pub struct Encoder<'a> {
        input: &'a [u8],
    }
    
    pub struct Decoder<'a> {
        input: &'a str,
    }
    
    pub fn encode(input: impl AsRef<[u8]>) -> Encoder {
        Encoder { input: input.as_ref() }
    }
    
    pub fn decode(input: &str) -> Decoder {
        Decoder { input }
    }
    
    impl<'a> Encoder<'a> {
        pub fn into_string(self) -> String {
            if self.input.is_empty() {
                return String::new();
            }
            
            // Count leading zeros
            let leading_zeros = self.input.iter().take_while(|&&b| b == 0).count();
            
            // Convert to base58
            let mut num = num_bigint::BigUint::from_bytes_be(self.input);
            let mut result = Vec::new();
            let base = num_bigint::BigUint::from(58u8);
            
            while num > num_bigint::BigUint::from(0u8) {
                let (quotient, remainder) = num.div_rem(&base);
                result.push(ALPHABET[remainder.to_u32_digits()[0] as usize]);
                num = quotient;
            }
            
            // Add leading '1's for leading zeros
            for _ in 0..leading_zeros {
                result.push(ALPHABET[0]);
            }
            
            result.reverse();
            String::from_utf8(result).unwrap()
        }
    }
    
    impl<'a> Decoder<'a> {
        pub fn into_vec(self) -> Result<Vec<u8>, ()> {
            if self.input.is_empty() {
                return Ok(Vec::new());
            }
            
            // Count leading '1's
            let leading_ones = self.input.chars().take_while(|&c| c == '1').count();
            
            // Convert from base58
            let mut num = num_bigint::BigUint::from(0u8);
            let base = num_bigint::BigUint::from(58u8);
            
            for c in self.input.chars() {
                let digit = ALPHABET.iter().position(|&b| b == c as u8).ok_or(())?;
                num = num * &base + num_bigint::BigUint::from(digit);
            }
            
            let mut result = num.to_bytes_be();
            
            // Add leading zeros for leading '1's
            for _ in 0..leading_ones {
                result.insert(0, 0);
            }
            
            Ok(result)
        }
    }
}

// Add num-bigint dependency
use num_bigint;