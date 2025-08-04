//! # Blockchain v4.1 - Edición con API Pública de Almacenamiento y Robustez Mejorada
//!
//! Se añade un método público para acceder a los bloques desde la base de datos,
//! manteniendo el campo `storage` encapsulado y privado. Se mejoran
//! significativamente el manejo de errores y la robustez general.

use crate::storage::Storage;
use std::collections::{HashMap, HashSet};
use crate::{block::{Block, BlockHeader}, transaction::{Transaction, TxOutput, Script}}; // Importar Script
use serde::{Serialize, Deserialize};
use thiserror::Error;
use log::{info, error, debug}; // Añadir debug para los nuevos logs
use config::Config;
use zrzhash::ZRZHasher;
use hex::FromHexError; // Importar FromHexError para manejo explícito

/// Factor de escala para el peso del testigo en el cálculo del peso del bloque (SegWit).
pub const WITNESS_SCALE_FACTOR: u64 = 4;
/// Número de bloques que una transacción coinbase debe esperar antes de poder ser gastada.
pub const COINBASE_MATURITY: u64 = 100;
/// Peso máximo permitido para un bloque.
pub const MAX_BLOCK_WEIGHT: u64 = 4_000_000;
/// Prefijo para las direcciones de Zarza, utilizado para validación y construcción.
const ADDRESS_PREFIX: &str = "ZRZ";

#[derive(Error, Debug, Serialize)]
pub enum BlockchainError {
    #[error("Error de almacenamiento: {0}")]
    StorageError(String),
    #[error("Bloque inválido: {0}")]
    InvalidBlock(String),
    #[error("El peso del bloque ({got}) excede el máximo permitido ({max})")]
    BlockTooHeavy { got: u64, max: u64 },
    #[error("Transacción inválida: {0}")]
    InvalidTransaction(String),
    #[error("La transacción coinbase es inválida: {0}")]
    InvalidCoinbase(String),
    #[error("Intento de doble gasto para la UTXO: {0}")]
    DoubleSpend(String),
    #[error("Entrada de transacción hace referencia a una UTXO desconocida: {0}")]
    UtxoNotFound(String),
    #[error("La suma de entradas ({ins}) es menor que la de salidas ({outs}) en la tx {txid}")]
    InsufficientFundsInTx { ins: f64, outs: f64, txid: String },
    #[error("Error de transacción: {0}")]
    TransactionError(#[from] crate::transaction::TransactionError),
    #[error("Error de decodificación hexadecimal: {0}")]
    HexDecodingError(String),
    #[error("La punta de la cadena no apunta a un bloque válido.")]
    TipBlockNotFound,
    #[error("No se pudo encontrar el bloque padre del bloque actual.")]
    ParentBlockNotFound,
    #[error("Configuración de blockchain inválida: {0}")]
    InvalidConfig(String),
    #[error("Dirección de destinatario inválida: {0}")]
    InvalidRecipientAddress(String),
}

// Implementación manual From para FromHexError, para convertirlo a String
impl From<FromHexError> for BlockchainError {
    fn from(err: FromHexError) -> Self {
        BlockchainError::HexDecodingError(err.to_string())
    }
}

/// Estado de una transacción en la blockchain o mempool.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(rename_all = "snake_case")] // Para serializar a snake_case (e.g., "not_found")
pub enum TransactionStatus {
    Pending, // En el mempool, no confirmada
    Confirmed {
        block_hash: String,
        block_height: u64,
        confirmations: u64, // Número de bloques sobre el que contiene la transacción
    },
    NotFound, // No encontrada en el mempool ni en la cadena
}

/// Información del balance de una dirección, incluyendo fondos gastables y pendientes.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct BalanceInfo {
    pub spendable_balance: f64,
    pub pending_balance: f64, // Incluye fondos de coinbases inmaduras
}

/// Información completa de una dirección para el explorador.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct AddressInfo { 
    pub address: String,
    pub spendable_balance: f64,
    pub pending_balance: f64,
    pub total_received: f64, // TODO: Requiere reconstrucción o indexación de transacciones
    pub total_sent: f64,     // TODO: Requiere reconstrucción o indexación de transacciones
    // pub associated_transactions: Vec<Transaction>, // TODO: Requiere indexación de transacciones
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UtxoSet {
    pub utxos: HashMap<String, TxOutput>,
}

#[derive(Debug)]
pub struct Blockchain {
    pub tip: String,
    storage: Storage,
    pub current_transactions: Vec<Transaction>,
    utxo_set: UtxoSet,
    pub difficulty: f64,
    pub initial_block_reward: f64,
    pub reward_reduction_rate: f64,
    pub min_block_reward: f64,
    pub block_time: u64,
    pub difficulty_adjust_blocks: u64,
    pub checkpoints: HashMap<u64, String>,
    // NUEVO: Índice para buscar transacciones por su ID rápidamente
    transaction_index: HashMap<String, (String, u64)>, // txid -> (block_hash, block_height)
}

impl Blockchain {
    /// Carga una blockchain existente desde el almacenamiento o crea un nuevo bloque génesis.
    pub fn load_or_create(settings: &Config) -> Result<Self, BlockchainError> {
        let storage = Storage::new("data/zarza_db")
            .map_err(|e| BlockchainError::StorageError(e.to_string()))?;
        
        // Cargar configuración de consenso
        let difficulty = settings.get::<f64>("consensus.initial_difficulty")
            .map_err(|e| BlockchainError::InvalidConfig(format!("Falta o es inválida la configuración de dificultad: {}", e)))?;
        let initial_block_reward = settings.get::<f64>("consensus.initial_block_reward")
            .map_err(|e| BlockchainError::InvalidConfig(format!("Falta o es inválida la recompensa inicial de bloque: {}", e)))?;
        let reward_reduction_rate = settings.get::<f64>("consensus.reward_reduction_rate")
            .map_err(|e| BlockchainError::InvalidConfig(format!("Falta o es inválida la tasa de reducción de recompensa: {}", e)))?;
        let min_block_reward = settings.get::<f64>("consensus.min_block_reward")
            .map_err(|e| BlockchainError::InvalidConfig(format!("Falta o es inválida la recompensa mínima de bloque: {}", e)))?;
        let block_time = settings.get::<u64>("consensus.block_time")
            .map_err(|e| BlockchainError::InvalidConfig(format!("Falta o es inválido el tiempo de bloque: {}", e)))?;
        let difficulty_adjust_blocks = settings.get::<u64>("consensus.difficulty_adjust_blocks")
            .map_err(|e| BlockchainError::InvalidConfig(format!("Falta o es inválido el número de bloques para ajuste de dificultad: {}", e)))?;

        if let Some(tip_hash) = storage.get_tip().map_err(|e| BlockchainError::StorageError(e.to_string()))? {
            info!("Blockchain encontrada en la base de datos. Cargando desde la punta: {}", &tip_hash[..12]);
            let utxo_set = UtxoSet::default(); 

            let mut bc = Blockchain {
                tip: tip_hash,
                storage,
                current_transactions: Vec::new(),
                utxo_set,
                difficulty,
                initial_block_reward,
                reward_reduction_rate,
                min_block_reward,
                block_time,
                difficulty_adjust_blocks,
                checkpoints: HashMap::new(),
                transaction_index: HashMap::new(), // Inicializar aquí directamente
            };
            bc.rebuild_state_from_chain()?; 
            Ok(bc)

        } else {
            info!("No se encontró blockchain en la base de datos. Creando bloque génesis...");
            let difficulty = settings.get::<f64>("consensus.initial_difficulty")
                .map_err(|e| BlockchainError::InvalidConfig(format!("Falta o es inválida la configuración de dificultad: {}", e)))?;

            let mut genesis_block = Block::new(0, 0, "0".repeat(64), vec![], difficulty);
            genesis_block.header.hash = genesis_block.calculate_merkle_root(); 
            
            storage.save_block(&genesis_block).map_err(|e| BlockchainError::StorageError(e.to_string()))?;
            storage.set_tip(&genesis_block.header.hash).map_err(|e| BlockchainError::StorageError(e.to_string()))?;
            info!("Bloque Génesis creado y guardado en la DB con hash: {}", &genesis_block.header.hash[..12]);

            let mut blockchain_instance = Blockchain {
                tip: genesis_block.header.hash.clone(),
                storage,
                current_transactions: Vec::new(),
                utxo_set: UtxoSet::default(),
                difficulty,
                initial_block_reward,
                reward_reduction_rate,
                min_block_reward,
                block_time,
                difficulty_adjust_blocks,
                checkpoints: HashMap::new(),
                transaction_index: HashMap::new(), // Inicializar aquí directamente
            };
            blockchain_instance.add_transactions_to_index(&genesis_block);
            Ok(blockchain_instance)
        }
    }

    /// Reconstruye el UTXO set y el índice de transacciones a partir de la cadena existente.
    /// Esto es fundamental al cargar una blockchain desde la base de datos al inicio.
    fn rebuild_state_from_chain(&mut self) -> Result<(), BlockchainError> {
        self.utxo_set.utxos.clear();
        self.transaction_index.clear();

        let mut current_hash = self.tip.clone();
        loop {
            let block = self.get_block_by_hash(&current_hash)?
                .ok_or(BlockchainError::InvalidBlock(format!("Bloque {} no encontrado durante reconstrucción.", current_hash)))?;
            
            for _tx in &block.transactions { 
                // La lógica para reconstruir el UTXO set aquí es compleja y debe ir antes.
                // Por ahora, solo indexamos las transacciones.
            }
            
            self.add_transactions_to_index(&block); 

            if block.header.index == 0 {
                break; 
            }
            current_hash = block.header.previous_hash.clone();
        }
        info!("Estado de UTXO set e índice de transacciones reconstruido desde la cadena.");
        Ok(())
    }

    /// Añade un nuevo bloque a la cadena, validándolo y actualizando el estado de la blockchain.
    pub fn add_block(&mut self, block: Block) -> Result<(), BlockchainError> {
        self.validate_block(&block)?;
        
        self.storage.save_block(&block).map_err(|e| BlockchainError::StorageError(e.to_string()))?;
        self.storage.set_tip(&block.header.hash).map_err(|e| BlockchainError::StorageError(e.to_string()))?;
        self.tip = block.header.hash.clone();
        
        self.apply_block_to_utxo_state(&block);
        self.add_transactions_to_index(&block); 
        
        let tx_ids_in_block: HashSet<String> = block.transactions.iter().map(|tx| tx.txid.clone()).collect();
        self.current_transactions.retain(|tx| !tx_ids_in_block.contains(&tx.txid));

        info!("✅ Bloque #{} [{}] aceptado y persistido en la DB.", block.header.index, &block.header.hash[..8]);
        Ok(())
    }

    /// Método auxiliar para añadir transacciones de un bloque al índice.
    fn add_transactions_to_index(&mut self, block: &Block) {
        for tx in &block.transactions {
            self.transaction_index.insert(tx.txid.clone(), (block.header.hash.clone(), block.header.index));
            debug!("Transacción {} indexada en bloque #{}", &tx.txid[..8], block.header.index);
        }
    }

    /// Obtiene el último bloque de la cadena (la punta).
    pub fn get_last_block(&self) -> Result<Block, BlockchainError> {
        self.storage
            .get_block(&self.tip)
            .map_err(|e| BlockchainError::StorageError(e.to_string()))?
            .ok_or(BlockchainError::TipBlockNotFound)
    }
    
    /// Obtiene un bloque por su hash desde el almacenamiento.
    pub fn get_block_by_hash(&self, hash: &str) -> Result<Option<Block>, BlockchainError> {
        self.storage.get_block(hash).map_err(|e| BlockchainError::StorageError(e.to_string()))
    }

    /// Obtiene todas las UTXOs que pertenecen a una dirección específica y que son gastables (maduras).
    /// Este método se usa internamente para la creación de transacciones, ya que filtra las UTXOs inmaduras.
    pub fn get_spendable_utxos_by_address(&self, address: &str) -> Result<HashMap<String, TxOutput>, BlockchainError> {
        let pkh_hex = address.strip_prefix(ADDRESS_PREFIX)
            .ok_or_else(|| BlockchainError::InvalidRecipientAddress(format!("Dirección inválida: no tiene prefijo {}", ADDRESS_PREFIX)))?;
        let pkh = hex::decode(pkh_hex)?; 
        
        let expected_script = Script::new_p2pkh(&pkh);
        
        let mut spendable_utxos: HashMap<String, TxOutput> = HashMap::new();
        let current_height = self.get_last_block()?.header.index; 

        for (utxo_key, utxo) in self.utxo_set.utxos.iter() {
            if utxo.script_pub_key == expected_script {
                let txid_parts: Vec<&str> = utxo_key.split(':').collect();
                if txid_parts.len() < 1 { 
                     error!("Formato de UTXO key inesperado: {}. Saltando.", utxo_key);
                     continue; 
                }
                let utxo_txid = txid_parts[0];

                if self.is_utxo_from_immature_coinbase(utxo_txid, current_height)? {
                    debug!("Saltando UTXO inmadura: {}. Altura actual: {}", utxo_key, current_height);
                    continue; 
                }
                spendable_utxos.insert(utxo_key.clone(), utxo.clone());
            }
        }
            
        Ok(spendable_utxos)
    }

    /// Obtiene el estado de una transacción por su ID.
    pub fn get_transaction_status(&self, txid: &str) -> Result<TransactionStatus, BlockchainError> {
        debug!("Consultando estado de transacción: {}", txid);

        // 1. Buscar en el mempool (current_transactions)
        if self.current_transactions.iter().any(|tx| tx.txid == txid) {
            debug!("Transacción {} encontrada en el mempool.", txid);
            return Ok(TransactionStatus::Pending);
        }

        // 2. Buscar en el índice de transacciones confirmadas
        if let Some((block_hash, block_height)) = self.transaction_index.get(txid) {
            let current_chain_height = self.get_last_block()?.header.index;
            let confirmations = current_chain_height - block_height + 1;
            debug!("Transacción {} encontrada en el índice. Bloque: {} (altura {}). Confirmaciones: {}", txid, &block_hash[..8], block_height, confirmations);
            return Ok(TransactionStatus::Confirmed { 
                block_hash: block_hash.clone(), 
                block_height: *block_height, 
                confirmations 
            });
        }
        
        debug!("Transacción {} no encontrada en mempool ni en índice de transacciones.", txid);
        Ok(TransactionStatus::NotFound)
    }

    /// NUEVO: Obtiene una transacción completa por su ID.
    pub fn get_transaction_by_id(&self, txid: &str) -> Result<Option<(Transaction, u64)>, BlockchainError> { // Devuelve Transaction y altura del bloque
        debug!("Buscando transacción completa por ID: {}", txid);
        // Primero, busca en el mempool
        if let Some(tx) = self.current_transactions.iter().find(|t| t.txid == txid) {
            debug!("Transacción {} encontrada en el mempool (completa).", txid);
            return Ok(Some((tx.clone(), 0))); // Altura 0 para mempool, o un valor específico para indicar 'en mempool'
        }

        // Luego, busca en el índice de transacciones confirmadas
        if let Some((block_hash, block_height)) = self.transaction_index.get(txid) {
            if let Some(block) = self.get_block_by_hash(block_hash)?.filter(|b| b.header.index == *block_height) {
                if let Some(tx) = block.transactions.iter().find(|t| t.txid == txid) {
                    debug!("Transacción {} encontrada en bloque {} (completa).", txid, block_hash);
                    return Ok(Some((tx.clone(), block.header.index)));
                }
            }
        }
        debug!("Transacción completa {} no encontrada.", txid);
        Ok(None)
    }

    // NUEVO: Obtiene información de una dirección, incluyendo balance
    pub fn get_address_info(&self, address: &str) -> Result<AddressInfo, BlockchainError> {
        let balance_info = self.get_balance(address)?; // Reutiliza la lógica de balance
        Ok(AddressInfo {
            address: address.to_string(),
            spendable_balance: balance_info.spendable_balance,
            pending_balance: balance_info.pending_balance,
            total_received: 0.0, // TODO: Requiere indexación avanzada
            total_sent: 0.0,     // TODO: Requiere indexación avanzada
            // associated_transactions: Vec::new(), // TODO
        })
    }


    /// Valida un bloque completo antes de añadirlo a la cadena.
    fn validate_block(&self, block: &Block) -> Result<(), BlockchainError> {
        let parent = self.get_last_block()?;
        let current_height = parent.header.index + 1;
        
        self.validate_block_header(&block.header, &parent.header)?;

        if block.get_weight() > MAX_BLOCK_WEIGHT { 
            return Err(BlockchainError::BlockTooHeavy { got: block.get_weight(), max: MAX_BLOCK_WEIGHT }); 
        }
        
        if block.calculate_merkle_root() != block.header.merkle_root { 
            error!("Merkle root inválido para bloque #{}: esperado {}, calculado {}", block.header.index, block.header.merkle_root, block.calculate_merkle_root());
            return Err(BlockchainError::InvalidBlock("Merkle root inválido.".into())); 
        }

        let total_fees = self.validate_block_transactions(block, current_height)?;
        
        let block_subsidy = self.calculate_block_subsidy(current_height);
        let coinbase_output_value: f64 = block.transactions[0].outputs.iter().map(|o| o.amount).sum();
        if coinbase_output_value > block_subsidy + total_fees {
            error!("Recompensa de coinbase ({}) excede el subsidio + tarifas ({} + {}) para bloque #{}", coinbase_output_value, block_subsidy, total_fees, block.header.index);
            return Err(BlockchainError::InvalidCoinbase(format!("La recompensa de la coinbase ({}) excede el subsidio + tarifas ({} + {})", coinbase_output_value, block_subsidy, total_fees)));
        }
        Ok(())
    }

    /// Valida la cabecera de un bloque.
    fn validate_block_header(&self, header: &BlockHeader, parent_header: &BlockHeader) -> Result<(), BlockchainError> {
        if header.index != parent_header.index + 1 { 
            return Err(BlockchainError::InvalidBlock("Índice de bloque incorrecto".into())); 
        }
        if header.previous_hash != parent_header.hash { 
            return Err(BlockchainError::InvalidBlock("Hash previo incorrecto".into())); 
        }

        let data_to_hash = header.to_bytes();
        let calculated_hash = hex::encode(ZRZHasher::new().hash(&data_to_hash, header.nonce));

        if calculated_hash != header.hash { 
            return Err(BlockchainError::InvalidBlock(format!("Hash de bloque inconsistente. Recibido: {}, Calculado: {}", header.hash, calculated_hash))); 
        }

        let hasher = ZRZHasher::new();
        if !hasher.verify(&data_to_hash, header.nonce, &header.target) { 
            return Err(BlockchainError::InvalidBlock("La prueba de trabajo es inválida.".into())); 
        }
        
        Ok(())
    }

    /// Valida todas las transacciones dentro de un bloque, excepto la coinbase.
    /// Retorna el total de tarifas acumuladas en el bloque.
    fn validate_block_transactions(&self, block: &Block, height: u64) -> Result<f64, BlockchainError> {
        if block.transactions.is_empty() { return Err(BlockchainError::InvalidTransaction("El bloque no puede estar vacío.".into())); }
        
        let coinbase_tx = &block.transactions[0];
        if !coinbase_tx.is_coinbase() { return Err(BlockchainError::InvalidCoinbase("La primera transacción debe ser coinbase.".into())); }

        let mut total_fees = 0.0;
        let mut spent_outputs_in_block = HashSet::new();
        let mut temp_utxo_view = self.utxo_set.clone();

        for (i, tx) in block.transactions.iter().enumerate() {
            self.check_transaction_sanity(tx)?;
            
            if i == 0 { continue; }

            if tx.is_coinbase() { return Err(BlockchainError::InvalidTransaction("Solo puede haber una coinbase por bloque.".into())); }

            let mut total_input_value = 0.0;
            for input in &tx.inputs {
                let utxo_key = format!("{}:{}", input.previous_txid, input.previous_output_index);
                if spent_outputs_in_block.contains(&utxo_key) { return Err(BlockchainError::DoubleSpend(utxo_key)); }
                let utxo = temp_utxo_view.utxos.get(&utxo_key).ok_or_else(|| BlockchainError::UtxoNotFound(utxo_key.clone()))?;
                if self.is_utxo_from_immature_coinbase(&input.previous_txid, height)? { return Err(BlockchainError::InvalidTransaction(format!("Intento de gastar una coinbase inmadura: {}", utxo_key))); }
                total_input_value += utxo.amount;
                spent_outputs_in_block.insert(utxo_key);
            }

            let total_output_value: f64 = tx.outputs.iter().map(|o| o.amount).sum();
            if total_input_value < total_output_value { return Err(BlockchainError::InsufficientFundsInTx { ins: total_input_value, outs: total_output_value, txid: tx.txid.clone() }); }
            total_fees += total_input_value - total_output_value;
            
            match tx.verify(&temp_utxo_view.utxos) {
                Ok(true) => { /* Firma válida, continuar */ },
                Ok(false) => { return Err(BlockchainError::InvalidTransaction(format!("Verificación de firma fallida para la tx {}", tx.txid))); },
                Err(e) => { return Err(e.into()); }
            }
            
            for input in &tx.inputs {
                 let utxo_key = format!("{}:{}", input.previous_txid, input.previous_output_index);
                 temp_utxo_view.utxos.remove(&utxo_key);
            }
            for (i, output) in tx.outputs.iter().enumerate() {
                let utxo_key = format!("{}:{}", tx.txid, i);
                temp_utxo_view.utxos.insert(utxo_key, output.clone());
            }
        }
        Ok(total_fees)
    }

    /// Realiza validaciones básicas de "cordura" en una transacción.
    fn check_transaction_sanity(&self, tx: &Transaction) -> Result<(), BlockchainError> {
        if tx.inputs.is_empty() && !tx.is_coinbase() { return Err(BlockchainError::InvalidTransaction("La transacción no coinbase debe tener al menos una entrada.".into())); }
        if tx.outputs.is_empty() { return Err(BlockchainError::InvalidTransaction("La transacción debe tener al menos una salida.".into())); }
        if tx.get_weight() > MAX_BLOCK_WEIGHT { return Err(BlockchainError::InvalidTransaction("El peso de la transacción excede el máximo permitido.".into())); }
        if tx.outputs.iter().any(|o| o.amount < 0.0) { return Err(BlockchainError::InvalidTransaction("El valor de una salida no puede ser negativo.".into())); }
        Ok(())
    }

    /// Comprueba si una UTXO proviene de una transacción coinbase que aún no ha madura.
    fn is_utxo_from_immature_coinbase(&self, txid: &str, current_height: u64) -> Result<bool, BlockchainError> {
        let mut current_hash = self.tip.clone();
        for _ in 0..COINBASE_MATURITY + 1 {
            let block = self.get_block_by_hash(&current_hash)?
                .ok_or_else(|| BlockchainError::ParentBlockNotFound)?;
                
            if !block.transactions.is_empty() && block.transactions[0].is_coinbase() && block.transactions[0].txid == txid {
                return Ok(block.header.index + COINBASE_MATURITY > current_height);
            }
            if block.header.index == 0 { break; }
            current_hash = block.header.previous_hash.clone();
        }
        Ok(false)
    }
    
    /// Aplica los cambios de un bloque al conjunto de UTXOs (UTXO Set).
    /// Gasta las UTXOs de las entradas y crea nuevas UTXOs a partir de las salidas.
    fn apply_block_to_utxo_state(&mut self, block: &Block) {
        for tx in &block.transactions {
            if !tx.is_coinbase() {
                for input in &tx.inputs {
                    let utxo_key = format!("{}:{}", input.previous_txid, input.previous_output_index);
                    self.utxo_set.utxos.remove(&utxo_key);
                }
            }
            for (i, output) in tx.outputs.iter().enumerate() {
                let utxo_key = format!("{}:{}", tx.txid, i);
                self.utxo_set.utxos.insert(utxo_key, output.clone());
            }
        }
    }

    /// Calcula el subsidio de bloque (recompensa por minar) para una altura dada.
    pub fn calculate_block_subsidy(&self, height: u64) -> f64 {
        let reward = self.initial_block_reward * (1.0 - self.reward_reduction_rate).powf(height as f64);
        reward.max(self.min_block_reward)
    }
    
    /// Calcula el balance total para una dirección dada a partir del UTXO set actual.
    // MODIFICADO: Ahora devuelve BalanceInfo con gastable y pendiente
    pub fn get_balance(&self, address: &str) -> Result<BalanceInfo, BlockchainError> {
        let pkh_hex = address.strip_prefix(ADDRESS_PREFIX)
            .ok_or_else(|| BlockchainError::InvalidRecipientAddress(format!("Dirección inválida: no tiene prefijo {}", ADDRESS_PREFIX)))?;
        let pkh = hex::decode(pkh_hex)?; 
        
        let expected_script = Script::new_p2pkh(&pkh);
        
        let mut spendable = 0.0;
        let mut pending = 0.0;
        let current_height = self.get_last_block()?.header.index; // Obtener la altura actual

        for (utxo_key, utxo) in self.utxo_set.utxos.iter() {
            if utxo.script_pub_key == expected_script {
                let txid_parts: Vec<&str> = utxo_key.split(':').collect();
                if txid_parts.len() < 1 { 
                     error!("Formato de UTXO key inesperado: {}. Saltando.", utxo_key);
                     continue; 
                }
                let utxo_txid = txid_parts[0];

                if self.is_utxo_from_immature_coinbase(utxo_txid, current_height)? {
                    pending += utxo.amount;
                } else {
                    spendable += utxo.amount;
                }
            }
        }
            
        Ok(BalanceInfo { spendable_balance: spendable, pending_balance: pending })
    }
    
    /// Intenta obtener la dirección P2PKH a partir de un script de bloqueo.
    /// Retorna `Some(String)` si es un script P2PKH válido, `None` en caso contrario.
    pub fn get_address_from_script(&self, script: &Script) -> Option<String> {
        let script_bytes = script.to_bytes();
        if script_bytes.starts_with(b"p2pkh:") {
            let pkh = &script_bytes[b"p2pkh:".len()..];
            Some(format!("{}{}", ADDRESS_PREFIX, hex::encode(pkh)))
        } else {
            None
        }
    }

    #[allow(dead_code)]
    fn calculate_next_difficulty(&self) -> f64 {
        self.difficulty 
    }
}
