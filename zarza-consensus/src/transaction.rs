//! # Módulo de Transacciones de Zarza v2.0 - Edición SegWit
//!
//! Esta es una reescritura fundamental del sistema de transacciones para introducir
//! una arquitectura inspirada en Segregated Witness (SegWit) y Pay-to-Script-Hash (P2SH).
//!
//! ## ¿Por qué esta mejora es "catastrófica"?
//!
//! 1.  **Solución a la Maleabilidad de Transacciones:**
//!     - Antes, la firma de una transacción formaba parte de los datos utilizados para
//!       calcular el ID de la transacción (txid). Un tercero podía modificar ligeramente
//!       la firma sin invalidarla, cambiando así el txid.
//!     - **SegWit soluciona esto moviendo los datos de la firma (el "testigo" o "witness")
//!       fuera de la estructura principal de la transacción.** El txid ahora se calcula
//!       solo a partir de los datos esenciales (entradas/salidas), haciéndolo inmutable.
//!
//! 2.  **Mayor Capacidad de Bloque:**
//!     - Los datos del testigo no cuentan para el "tamaño" base de una transacción, sino
//!       para su "peso". Se introduce un nuevo límite de "peso de bloque" en lugar de
//!       un "tamaño de bloque". Esto incentiva el uso de transacciones SegWit y permite,
//!       en la práctica, que quepan más transacciones en un bloque.
//!
//! 3.  **Habilitación de Capas Futuras (Como Lightning Network):**
//!     - La inmutabilidad de los txids es un requisito fundamental para protocolos de
//!       segunda capa como la Lightning Network, ya que necesitan IDs de transacción
//!       predecibles.
//!
//! 4.  **Pay-to-Script-Hash (P2SH):**
//!     - Permite enviar fondos a un "hash de un script" en lugar de a un hash de una clave
//!       pública. El destinatario puede gastar los fondos proporcionando el script original
//!       y los datos que lo satisfacen (ej. múltiples firmas). Esto abre la puerta a:
//!         - **Carteras multifirma (Multisig):** Requieren M de N firmas para gastar.
//!         - **Transacciones con bloqueo de tiempo (Timelocks).**
//!         - Y mucho más, sin que el emisor necesite conocer la complejidad de la transacción.

use serde::{Serialize, Deserialize};
use zrzhash::ZRZHasher;
use crate::wallet::Wallet; // Necesario para `Wallet::hash_pub_key` y `Wallet::verify_signature`
use crate::blockchain::WITNESS_SCALE_FACTOR;
use std::collections::HashMap;
use thiserror::Error;
use log::error; // Solo error es usado ahora
use hex::FromHexError; // Importar FromHexError para la implementación From

/// Prefijo para las direcciones de Zarza, utilizado para validación y construcción.
const ADDRESS_PREFIX: &str = "ZRZ";

// --- Estructuras de Scripting ---

/// Representa un script de bloqueo (locking script) o de desbloqueo (unlocking script).
/// En esta implementación es simple, pero puede expandirse a un lenguaje completo.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Script(pub Vec<u8>);

impl Script {
    /// Crea un script de bloqueo estándar Pay-to-Public-Key-Hash (P2PKH).
    /// El script básicamente dice: "para gastar, proporciona la clave pública que hashea a
    /// este valor y una firma válida de esa clave".
    pub fn new_p2pkh(pub_key_hash: &[u8]) -> Self {
        let mut script_bytes = Vec::new();
        // Prefijo para identificar el tipo de script. Podría ser un opcode en una VM real.
        script_bytes.extend_from_slice(b"p2pkh:");
        script_bytes.extend_from_slice(pub_key_hash);
        Script(script_bytes)
    }

    /// Crea un script de desbloqueo para una transacción P2PKH.
    /// Contendría la firma y la clave pública necesaria para satisfacer el script de bloqueo.
    pub fn new_unlocking_script(signature: Vec<u8>, pub_key: Vec<u8>) -> Self {
        let mut script_bytes = Vec::new();
        script_bytes.extend_from_slice(&signature);
        script_bytes.extend_from_slice(&pub_key);
        Script(script_bytes)
    }

    /// Retorna los bytes brutos del script.
    pub fn to_bytes(&self) -> &[u8] {
        &self.0
    }
}

// --- Estructuras de Transacción (Arquitectura SegWit) ---

/// La entrada de una transacción. Ya no contiene la firma directamente.
/// En su lugar, apunta a un testigo (`witness`) en la transacción.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct TxInput {
    /// El ID de la transacción de la que se está gastando la salida.
    pub previous_txid: String,
    /// El índice de la salida en la transacción anterior.
    pub previous_output_index: u32,
    /// El script de desbloqueo. Para transacciones pre-SegWit, estaría aquí.
    /// Para SegWit (P2WPKH), esto es normalmente vacío.
    pub script_sig: Script,
    /// El número de secuencia, utilizado para reemplazo de transacciones y timelocks.
    pub sequence: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct TxOutput {
    pub amount: f64,
    /// El script de bloqueo que define las condiciones para gastar esta salida.
    pub script_pub_key: Script,
}

/// Representa el "testigo" de una transacción SegWit.
/// Contiene todos los datos de firma, separados de la transacción principal.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct TxWitness {
    /// Una pila de datos por cada entrada de la transacción.
    /// Para una entrada P2PKH, esto contendría `[<signature>, <public_key>]`.
    pub stack: Vec<Vec<u8>>,
}

/// La estructura de transacción principal, ahora con soporte para SegWit.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Transaction {
    /// ID de la transacción (hash de los datos `core`).
    pub txid: String,
    /// El "witness" transaction ID (hash de los datos `core` + `witness`).
    /// Es inmutable y soluciona la maleabilidad.
    pub wtxid: String,

    // --- Datos Core (Usados para el TXID) ---
    pub version: u32,
    pub inputs: Vec<TxInput>,
    pub outputs: Vec<TxOutput>,
    pub lock_time: u32,

    // --- Datos del Testigo (Segregated Witness Data) ---
    /// Los datos de la firma para cada entrada. Cada elemento se corresponde con un `TxInput`.
    pub witness: Vec<TxWitness>,
}

#[derive(Error, Debug, Clone, PartialEq, Serialize)] // AÑADIDO: Derive para Serialize
pub enum TransactionError {
    #[error("Error de decodificación hexadecimal: {0}")]
    HexDecodingError(String), // Cambiado FromHexError a String para serialización
    #[error("Dirección de destinatario inválida: {0}")]
    InvalidRecipientAddress(String),
    #[error("Índice de entrada fuera de rango para el testigo: {0}")]
    WitnessIndexOutOfRange(usize),
    #[error("Pila de testigo inválida para la entrada {0}: se esperaban {1} elementos, se encontraron {2}")]
    InvalidWitnessStack(usize, usize, usize),
    #[error("Clave pública del testigo no corresponde al script de la UTXO en la entrada {0}")]
    WitnessPubKeyMismatch(usize),
    #[error("Firma inválida para la entrada {0}")]
    InvalidSignature(usize),
    #[error("UTXO para la entrada {0} no encontrada: {1}")]
    UtxoNotFound(usize, String),
    #[error("Error al preparar los datos para la firma: {0}")]
    SigningDataPreparationError(String),
}

// Implementación manual From para FromHexError, para convertirlo a String en TransactionError
impl From<FromHexError> for TransactionError {
    fn from(err: FromHexError) -> Self {
        TransactionError::HexDecodingError(err.to_string())
    }
}

impl Transaction {
    /// Crea una nueva transacción estándar (no coinbase).
    /// Inicializa la transacción y calcula sus hashes.
    pub fn new_legacy(inputs: Vec<TxInput>, outputs: Vec<TxOutput>) -> Self {
        let mut tx = Transaction {
            txid: String::new(),
            wtxid: String::new(),
            version: 1,
            inputs,
            outputs,
            lock_time: 0,
            witness: vec![],
        };
        tx.recalculate_hashes();
        tx
    }
    
    /// Crea una transacción coinbase especial.
    /// Retorna un `Result` debido a la decodificación de la dirección.
    pub fn new_coinbase(recipient_address: &str, amount: f64, height: u64) -> Result<Self, TransactionError> {
        // La transacción coinbase no tiene entradas previas; su input es especial.
        let input = TxInput {
            previous_txid: "0".repeat(64), // TXID de ceros para coinbase
            previous_output_index: u32::MAX, // Índice máximo para coinbase
            script_sig: Script(height.to_le_bytes().to_vec()), // Altura del bloque en script_sig (BIP34)
            sequence: u32::MAX, // Valor de secuencia estándar
        };

        // Decodificar el hash de la clave pública del destinatario
        let pub_key_hash_hex = recipient_address.strip_prefix(ADDRESS_PREFIX)
            .unwrap_or(recipient_address);
        let pub_key_hash = hex::decode(pub_key_hash_hex)
            .map_err(|e| TransactionError::InvalidRecipientAddress(format!("No se pudo decodificar hash de clave pública de coinbase: {}", e)))?;

        let output = TxOutput {
            amount,
            script_pub_key: Script::new_p2pkh(&pub_key_hash),
        };

        let mut tx = Transaction {
            txid: String::new(),
            wtxid: String::new(),
            version: 1,
            inputs: vec![input],
            outputs: vec![output],
            lock_time: 0,
            witness: vec![], // Las coinbase no suelen tener witness
        };
        tx.recalculate_hashes();
        Ok(tx)
    }
    
    /// Recalcula el txid (hash de los datos core) y wtxid (hash de core + witness).
    /// Debe llamarse después de cualquier modificación en los inputs, outputs o witness.
    pub fn recalculate_hashes(&mut self) {
        let core_data = self.serialize_core();
        let witness_data = self.serialize_witness();
        
        let hasher = ZRZHasher::new();
        // El txid se calcula SÓLO sobre los datos esenciales (sin testigo)
        self.txid = hex::encode(hasher.hash(&core_data, 0));
        
        // El wtxid se calcula sobre los datos esenciales MÁS el testigo
        let mut full_data = core_data;
        full_data.extend(witness_data);
        self.wtxid = hex::encode(hasher.hash(&full_data, 0));
    }

    /// Serializa solo los datos principales de la transacción (sin el testigo) en un vector de bytes.
    /// Este es el conjunto de datos que se usa para calcular el `txid`.
    fn serialize_core(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(&self.version.to_le_bytes());
        
        // Número de entradas
        bytes.extend(&(self.inputs.len() as u64).to_le_bytes());
        for input in &self.inputs {
            bytes.extend(input.previous_txid.as_bytes());
            bytes.extend(&input.previous_output_index.to_le_bytes());
            // Longitud del script_sig
            bytes.extend(&(input.script_sig.0.len() as u64).to_le_bytes());
            bytes.extend(&input.script_sig.0);
            bytes.extend(&input.sequence.to_le_bytes());
        }
        
        // Número de salidas
        bytes.extend(&(self.outputs.len() as u64).to_le_bytes());
        for output in &self.outputs {
            bytes.extend(&output.amount.to_le_bytes());
            // Longitud del script_pub_key
            bytes.extend(&(output.script_pub_key.0.len() as u64).to_le_bytes());
            bytes.extend(&output.script_pub_key.0);
        }
        bytes.extend(&self.lock_time.to_le_bytes());
        bytes
    }

    /// Serializa solo los datos del testigo en un vector de bytes.
    /// Este es el conjunto de datos que se añade para calcular el `wtxid`.
    fn serialize_witness(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        // Número de testigos (debe coincidir con el número de entradas)
        bytes.extend(&(self.witness.len() as u64).to_le_bytes());
        for wit in &self.witness {
            // Número de elementos en la pila de cada testigo
            bytes.extend(&(wit.stack.len() as u64).to_le_bytes());
            for item in &wit.stack {
                // Longitud de cada elemento de la pila
                bytes.extend(&(item.len() as u64).to_le_bytes());
                bytes.extend(item);
            }
        }
        bytes
    }

    /// Devuelve los datos que deben ser firmados para una entrada específica (Sighash).
    /// Esta es una parte crucial de SegWit (BIP143).
    ///
    /// # Argumentos
    /// - `input_index`: El índice de la entrada que se está firmando.
    /// - `utxo_script_pub_key`: El script de bloqueo de la UTXO que se está gastando.
    /// - `utxo_amount`: El monto de la UTXO que se está gastando.
    ///
    /// Retorna un `Result` que contiene el vector de bytes a firmar o un `TransactionError`.
    pub fn to_bytes_for_signing(&self, input_index: usize, utxo_script_pub_key: &Script, utxo_amount: f64) -> Result<Vec<u8>, TransactionError> {
        // Implementación simplificada del hash de firma de SegWit (BIP-143).
        // Una implementación completa de Bitcoin incluiría hashes de entradas,
        // hashes de secuencias, y hashes de salidas de forma más compleja.
        
        if input_index >= self.inputs.len() {
            return Err(TransactionError::SigningDataPreparationError(format!("Índice de entrada para firma fuera de rango: {}", input_index)));
        }

        let mut bytes = Vec::new();
        bytes.extend(&self.version.to_le_bytes());

        // Para el `SIGHASH_ALL` simplificado (como se implementa aquí),
        // incluimos un resumen de todas las entradas (sólo previous_outpoint y secuencia)
        // y un hash de todas las salidas.
        // Sin embargo, en esta implementación actual, solo se incluyen datos directamente
        // relevantes para la entrada específica, simplificando del BIP143 completo.
        // Si se desea el BIP143 completo, se necesita un hash de los outpoints y de las secuencias.

        // Datos específicos de la entrada que se está firmando:
        let input = &self.inputs[input_index];
        bytes.extend(input.previous_txid.as_bytes());
        bytes.extend(&input.previous_output_index.to_le_bytes());
        bytes.extend(utxo_script_pub_key.to_bytes()); // El script de la UTXO original
        bytes.extend(&utxo_amount.to_le_bytes());
        bytes.extend(&input.sequence.to_le_bytes());

        // Incluimos los hashes de las salidas (o serializamos directamente todas las salidas)
        // Por simplicidad, aquí serializamos directamente todas las salidas.
        bytes.extend(&(self.outputs.len() as u64).to_le_bytes());
        for output in &self.outputs {
            bytes.extend(&output.amount.to_le_bytes());
            bytes.extend(&(output.script_pub_key.0.len() as u64).to_le_bytes());
            bytes.extend(&output.script_pub_key.0);
        }
        
        bytes.extend(&self.lock_time.to_le_bytes());
        
        Ok(bytes)
    }
    
    /// Comprueba si la transacción es una transacción coinbase.
    pub fn is_coinbase(&self) -> bool {
        self.inputs.len() == 1 && self.inputs[0].previous_txid == "0".repeat(64) && self.inputs[0].previous_output_index == u32::MAX
    }

    /// Verifica todas las firmas de las entradas de la transacción.
    /// Esta función requiere acceso al conjunto de UTXOs para obtener
    /// el `script_pub_key` y el `amount` de las salidas que se están gastando.
    ///
    /// # Argumentos
    /// - `utxos`: Un mapa de UTXOs disponibles, donde la clave es "txid:output_index".
    ///
    /// Retorna `Ok(true)` si todas las firmas son válidas, `Err(TransactionError)` en caso contrario.
    pub fn verify(&self, utxos: &HashMap<String, TxOutput>) -> Result<bool, TransactionError> {
        if self.is_coinbase() {
            return Ok(true); // Las transacciones coinbase no necesitan firma.
        }

        if self.inputs.len() != self.witness.len() {
            error!("El número de entradas ({}) no coincide con el número de testigos ({}).", self.inputs.len(), self.witness.len());
            return Err(TransactionError::SigningDataPreparationError("Número de entradas y testigos no coinciden".into()));
        }

        for (i, input) in self.inputs.iter().enumerate() {
            let utxo_key = format!("{}:{}", input.previous_txid, input.previous_output_index);
            let utxo_to_spend = match utxos.get(&utxo_key) {
                Some(u) => u,
                None => {
                    error!("UTXO para la entrada {} no encontrada.", i);
                    return Err(TransactionError::UtxoNotFound(i, utxo_key));
                }
            };
            
            let witness_stack = &self.witness.get(i)
                .ok_or(TransactionError::WitnessIndexOutOfRange(i))?
                .stack;

            // Para P2WPKH, la pila del testigo debe contener [firma, clave_pública]
            if witness_stack.len() != 2 {
                error!("La pila del testigo para la entrada {} debe tener 2 elementos (firma, clave_pública).", i);
                return Err(TransactionError::InvalidWitnessStack(i, 2, witness_stack.len()));
            }
            let signature_bytes = &witness_stack[0];
            let pub_key_bytes = &witness_stack[1];

            // 1. Recrear el script de bloqueo esperado a partir de la clave pública del testigo
            let pub_key_hash = Wallet::hash_pub_key(pub_key_bytes);
            let expected_script = Script::new_p2pkh(&pub_key_hash);

            // 2. Comprobar que el script de bloqueo de la UTXO gastada coincide
            //    con el que se deriva de la clave pública proporcionada en el testigo.
            if utxo_to_spend.script_pub_key != expected_script {
                error!("La clave pública del testigo no corresponde a la UTXO que se está gastando en la entrada {}.", i);
                return Err(TransactionError::WitnessPubKeyMismatch(i));
            }

            // 3. Crear el mensaje de datos (Sighash) que fue firmado, siguiendo BIP-143.
            let data_to_verify = self.to_bytes_for_signing(i, &utxo_to_spend.script_pub_key, utxo_to_spend.amount)?;

            // 4. Verificar la firma usando la clave pública, los datos de firma y la firma.
            if !Wallet::verify_signature(pub_key_bytes, &data_to_verify, signature_bytes) {
                error!("Firma inválida para la entrada {}.", i);
                return Err(TransactionError::InvalidSignature(i));
            }
        }
        
        Ok(true)
    }
    
    /// Calcula el peso de la transacción según las reglas de SegWit (BIP141).
    /// Peso = 4 * (tamaño base) + 1 * (tamaño del testigo).
    pub fn get_weight(&self) -> u64 {
        let core_size = self.serialize_core().len() as u64;
        let witness_size = self.serialize_witness().len() as u64;
        
        // El peso incentiva el uso de SegWit, ya que el testigo es "más barato"
        // en términos de límite de bloque.
        core_size * WITNESS_SCALE_FACTOR + witness_size
    }
}