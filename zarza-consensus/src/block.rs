//! # Módulo de Bloques v2.0 - Edición SegWit
//!
//! La estructura del bloque ha sido rediseñada para ser compatible con Segregated Witness.
//!
//! ## Cambios Clave:
//!
//! - **BlockHeader:** La mayoría de los metadatos del bloque (índice, hashes, nonce)
//!   se mueven a una estructura `BlockHeader` separada. Esto es más limpio y eficiente.
//!
//! - **Cálculo de Merkle Root:** Se implementa la lógica para calcular el Merkle Root
//!   a partir de los `wtxid` de las transacciones, lo cual es esencial para la
//!   integridad del bloque.
//!
//! - **Cálculo de Peso:** El bloque ahora tiene un método `get_weight` que calcula
//!   su peso total según las reglas de SegWit, que el consenso utilizará para
//!   la validación.

use serde::{Serialize, Deserialize};
use crate::transaction::Transaction;
use crate::blockchain::{WITNESS_SCALE_FACTOR};
use zrzhash::ZRZHasher;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct BlockHeader {
    pub index: u64,
    pub timestamp: i64,
    pub previous_hash: String,
    pub hash: String,
    pub nonce: u64,
    pub target: [u8; 32],
    pub merkle_root: String,
}

impl BlockHeader {
    /// Serializa los datos de la cabecera para ser hasheados en la Prueba de Trabajo.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = vec![];
        bytes.extend(&self.index.to_le_bytes());
        bytes.extend(&self.timestamp.to_le_bytes());
        bytes.extend(self.previous_hash.as_bytes());
        bytes.extend(self.merkle_root.as_bytes());
        bytes.extend(&self.target);
        bytes
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Block {
    pub header: BlockHeader,
    pub transactions: Vec<Transaction>,
}

impl Block {
    pub fn new(
        index: u64,
        timestamp: i64,
        previous_hash: String,
        transactions: Vec<Transaction>,
        difficulty: f64,
    ) -> Self {
        let merkle_root = Block::calculate_merkle_root_from_txs(&transactions);
        let target = Self::calculate_target(difficulty);
        
        let header = BlockHeader {
            index,
            timestamp,
            previous_hash,
            hash: String::new(),
            nonce: 0,
            target,
            merkle_root,
        };

        Block {
            header,
            transactions,
        }
    }

    pub fn calculate_merkle_root_from_txs(transactions: &[Transaction]) -> String {
        if transactions.is_empty() {
            return "0".repeat(64);
        }
        let mut merkle_tree: Vec<String> = transactions.iter().map(|tx| tx.wtxid.clone()).collect();
        while merkle_tree.len() > 1 {
            if merkle_tree.len() % 2 != 0 {
                merkle_tree.push(merkle_tree.last().unwrap().clone());
            }
            let mut next_level = Vec::new();
            for chunk in merkle_tree.chunks(2) {
                let mut combined = chunk[0].as_bytes().to_vec();
                combined.extend_from_slice(chunk[1].as_bytes());
                let hash = hex::encode(ZRZHasher::new().hash(&combined, 0));
                next_level.push(hash);
            }
            merkle_tree = next_level;
        }
        merkle_tree.first().unwrap_or(&"0".repeat(64)).to_string()
    }
    
    pub fn calculate_merkle_root(&self) -> String {
        Self::calculate_merkle_root_from_txs(&self.transactions)
    }

    pub fn calculate_target(difficulty: f64) -> [u8; 32] {
        let mut target = [0xff; 32];
        if difficulty <= 0.0 { return target; }

        let leading_zeros = (difficulty.floor() as u64 / 8) as usize;
        let remainder = difficulty.floor() as u64 % 8;

        for i in 0..leading_zeros {
            if i < 32 {
                target[i] = 0;
            }
        }

        if leading_zeros < 32 {
            target[leading_zeros] = 0xff >> remainder;
        }

        target
    }

    pub fn get_weight(&self) -> u64 {
        let total_txs_weight: u64 = self.transactions.iter().map(|tx| tx.get_weight()).sum();
        let header_weight = (self.header.to_bytes().len() as u64) * WITNESS_SCALE_FACTOR;
        total_txs_weight + header_weight
    }
}

// --- LÓGICA DE CONVERSIÓN AÑADIDA AQUÍ ---
// Esto es legal porque tanto `Block` como `BlockHeader` están definidos en este crate.
impl From<&Block> for BlockHeader {
    fn from(block: &Block) -> Self {
        block.header.clone()
    }
}