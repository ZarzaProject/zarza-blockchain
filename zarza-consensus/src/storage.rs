//! # Módulo de Almacenamiento con Sled
//!
//! Este módulo encapsula toda la lógica de interacción con la base de datos
//! embebida `sled`. Proporciona una API de alto nivel para que la blockchain
//! guarde y recupere bloques y otros metadatos.

use crate::block::Block;
use sled::Db; // Se elimina la importación no utilizada `IVec`
use std::error::Error;

const BLOCKS_TREE_NAME: &[u8] = b"blocks";
const METADATA_TREE_NAME: &[u8] = b"metadata";
const TIP_KEY: &[u8] = b"tip"; // Clave para guardar el hash del último bloque

// --- CORRECCIÓN FINAL ---
// Añadimos `#[derive(Debug)]` para que la struct Blockchain pueda derivar Debug.
#[derive(Debug)]
pub struct Storage {
    db: Db,
}

impl Storage {
    /// Abre o crea una nueva base de datos en la ruta especificada.
    pub fn new(path: &str) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let db = sled::open(path)?;
        Ok(Storage { db })
    }

    /// Guarda un bloque en la base de datos.
    /// Los bloques se guardan usando su hash como clave.
    pub fn save_block(&self, block: &Block) -> Result<(), Box<dyn Error + Send + Sync>> {
        let blocks_tree = self.db.open_tree(BLOCKS_TREE_NAME)?;
        let block_hash = hex::decode(&block.header.hash)?;
        let block_data = bincode::serialize(block)?;
        blocks_tree.insert(block_hash, block_data)?;
        Ok(())
    }

    /// Obtiene un bloque de la base de datos por su hash.
    pub fn get_block(&self, hash: &str) -> Result<Option<Block>, Box<dyn Error + Send + Sync>> {
        let blocks_tree = self.db.open_tree(BLOCKS_TREE_NAME)?;
        let block_hash = hex::decode(hash)?;
        
        match blocks_tree.get(block_hash)? {
            Some(ivec) => {
                let block: Block = bincode::deserialize(&ivec)?;
                Ok(Some(block))
            }
            None => Ok(None),
        }
    }

    /// Guarda el hash del último bloque de la cadena (la "punta").
    pub fn set_tip(&self, hash: &str) -> Result<(), Box<dyn Error + Send + Sync>> {
        let metadata_tree = self.db.open_tree(METADATA_TREE_NAME)?;
        metadata_tree.insert(TIP_KEY, hash.as_bytes())?;
        // `flush` asegura que los datos se escriban en el disco inmediatamente.
        self.db.flush()?;
        Ok(())
    }

    /// Obtiene el hash de la punta de la cadena.
    pub fn get_tip(&self) -> Result<Option<String>, Box<dyn Error + Send + Sync>> {
        let metadata_tree = self.db.open_tree(METADATA_TREE_NAME)?;
        let tip_ivec = metadata_tree.get(TIP_KEY)?;

        Ok(tip_ivec.map(|iv| String::from_utf8(iv.to_vec()).unwrap()))
    }
}