use crate::{Transaction, hash_sha3_256};

pub fn calculate_merkle_root(transactions: &[Transaction]) -> [u8; 32] {
    if transactions.is_empty() {
        return [0u8; 32];
    }
    
    let mut hashes: Vec<[u8; 32]> = transactions
        .iter()
        .map(|tx| tx.hash())
        .collect();
    
    while hashes.len() > 1 {
        let mut next_level = Vec::new();
        
        for chunk in hashes.chunks(2) {
            let combined = if chunk.len() == 2 {
                let mut combined_data = Vec::new();
                combined_data.extend_from_slice(&chunk[0]);
                combined_data.extend_from_slice(&chunk[1]);
                combined_data
            } else {
                // If odd number, duplicate the last hash
                let mut combined_data = Vec::new();
                combined_data.extend_from_slice(&chunk[0]);
                combined_data.extend_from_slice(&chunk[0]);
                combined_data
            };
            
            next_level.push(hash_sha3_256(&combined_data));
        }
        
        hashes = next_level;
    }
    
    hashes[0]
}

pub struct MerkleTree {
    pub root: [u8; 32],
    pub leaves: Vec<[u8; 32]>,
}

impl MerkleTree {
    pub fn new(transactions: &[Transaction]) -> Self {
        let leaves: Vec<[u8; 32]> = transactions
            .iter()
            .map(|tx| tx.hash())
            .collect();
        
        let root = calculate_merkle_root(transactions);
        
        Self { root, leaves }
    }
    
    pub fn generate_proof(&self, tx_index: usize) -> Option<MerkleProof> {
        if tx_index >= self.leaves.len() {
            return None;
        }
        
        let mut proof = Vec::new();
        let mut hashes = self.leaves.clone();
        let mut index = tx_index;
        
        while hashes.len() > 1 {
            let mut next_level = Vec::new();
            let mut next_index = 0;
            
            for (i, chunk) in hashes.chunks(2).enumerate() {
                if i * 2 == index || i * 2 + 1 == index {
                    next_index = i;
                    
                    if chunk.len() == 2 {
                        let sibling = if index % 2 == 0 { chunk[1] } else { chunk[0] };
                        proof.push(ProofNode {
                            hash: sibling,
                            is_right: index % 2 == 0,
                        });
                    }
                }
                
                let combined = if chunk.len() == 2 {
                    let mut combined_data = Vec::new();
                    combined_data.extend_from_slice(&chunk[0]);
                    combined_data.extend_from_slice(&chunk[1]);
                    hash_sha3_256(&combined_data)
                } else {
                    let mut combined_data = Vec::new();
                    combined_data.extend_from_slice(&chunk[0]);
                    combined_data.extend_from_slice(&chunk[0]);
                    hash_sha3_256(&combined_data)
                };
                
                next_level.push(combined);
            }
            
            hashes = next_level;
            index = next_index;
        }
        
        Some(MerkleProof {
            leaf_hash: self.leaves[tx_index],
            proof_nodes: proof,
            root: self.root,
        })
    }
}

#[derive(Debug, Clone)]
pub struct MerkleProof {
    pub leaf_hash: [u8; 32],
    pub proof_nodes: Vec<ProofNode>,
    pub root: [u8; 32],
}

#[derive(Debug, Clone)]
pub struct ProofNode {
    pub hash: [u8; 32],
    pub is_right: bool, // true if this node should be on the right when hashing
}

impl MerkleProof {
    pub fn verify(&self) -> bool {
        let mut current_hash = self.leaf_hash;
        
        for node in &self.proof_nodes {
            let combined_data = if node.is_right {
                let mut data = Vec::new();
                data.extend_from_slice(&current_hash);
                data.extend_from_slice(&node.hash);
                data
            } else {
                let mut data = Vec::new();
                data.extend_from_slice(&node.hash);
                data.extend_from_slice(&current_hash);
                data
            };
            
            current_hash = hash_sha3_256(&combined_data);
        }
        
        current_hash == self.root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Transaction, Address};
    
    #[test]
    fn test_merkle_root_single_transaction() {
        let tx = Transaction::coinbase(
            Address::from_string("test_address").unwrap(),
            100,
            0,
        );
        
        let root = calculate_merkle_root(&[tx.clone()]);
        assert_eq!(root, tx.hash());
    }
    
    #[test]
    fn test_merkle_proof() {
        let transactions = vec![
            Transaction::coinbase(Address::from_string("addr1").unwrap(), 100, 0),
            Transaction::coinbase(Address::from_string("addr2").unwrap(), 200, 0),
            Transaction::coinbase(Address::from_string("addr3").unwrap(), 300, 0),
        ];
        
        let tree = MerkleTree::new(&transactions);
        let proof = tree.generate_proof(1).unwrap();
        
        assert!(proof.verify());
        assert_eq!(proof.leaf_hash, transactions[1].hash());
        assert_eq!(proof.root, tree.root);
    }
}