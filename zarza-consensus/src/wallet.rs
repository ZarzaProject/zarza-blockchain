//! # Cartera Zarza v2.0 - Edición con Soporte para SegWit
//!
//! Esta cartera ha sido completamente rediseñada para trabajar con la nueva
//! estructura de transacciones inspirada en Segregated Witness. Ahora puede
//! crear transacciones más seguras, complejas y eficientes.
//!
//! ## Mejoras Fundamentales:
//!
//! - **Creación de Transacciones SegWit:** El método `create_transaction` ahora
//!   construye transacciones donde las firmas se colocan en la sección 'witness',
//!   haciendo que el `txid` sea inmutable.
//!
//! - **Generación de Direcciones P2PKH:** Las direcciones ya no son un simple hash de
//!   la clave pública. Ahora se derivan de un "Pay-to-Public-Key-Hash", que es
//!   el estándar y mejora la privacidad y seguridad.
//!
//! - **Lógica de Firma Avanzada (BIP-143):** La cartera ahora firma las transacciones
//!   siguiendo las reglas de SegWit. Esto implica hashear no solo las salidas,
//! sino también las UTXOs que se están gastando, lo que previene ciertos tipos de
//!   ataques de repetición en diferentes blockchains.
//!
//! - **Abstracción de Scripts:** La cartera interactúa con la nueva estructura `Script`,
//!   preparando el camino para que en el futuro pueda manejar scripts más complejos
//!   como P2SH (Pay-to-Script-Hash) para carteras multifirma.

use thiserror::Error;
use crate::transaction::{Transaction, TxInput, TxOutput, Script, TxWitness};
use std::collections::HashMap;
use ed25519_dalek::{Signer, Verifier, SigningKey, VerifyingKey, Signature, SECRET_KEY_LENGTH};
use rand::rngs::OsRng;
use sha2::{Sha256, Digest};

/// Umbral mínimo para evitar la creación de salidas de "polvo" (cambio insignificante).
/// Cualquier cambio por debajo de este valor se considerará una tarifa.
const DUST_THRESHOLD: f64 = 0.000001;
/// Prefijo para las direcciones de Zarza.
const ADDRESS_PREFIX: &str = "ZRZ";

#[derive(Error, Debug)]
pub enum WalletError {
    #[error("Error al generar claves: {0}")]
    KeyGenerationError(String),
    #[error("La clave privada proporcionada tiene un formato o longitud inválida")]
    InvalidPrivateKey,
    #[error("Fondos insuficientes para cubrir el monto y la tarifa. Necesario: {needed}, disponible: {available}")]
    InsufficientFunds { needed: f64, available: f64 },
    #[error("Error al firmar la transacción: {0}")]
    SigningError(String),
    #[error("No se encontraron UTXOs válidas que pertenezcan a esta cartera")]
    NoUtxosFoundForWallet,
    #[error("No se pudo parsear la dirección del destinatario: {0}")]
    InvalidRecipientAddress(String),
    #[error("Error de decodificación hexadecimal: {0}")]
    HexDecodingError(#[from] hex::FromHexError),
    #[error("Error de análisis de entero: {0}")]
    ParseIntError(#[from] std::num::ParseIntError),
}

pub struct Wallet {
    keypair: SigningKey,
    pub_key: VerifyingKey,
    address: String,
    pub_key_hash: Vec<u8>,
}

impl Wallet {
    /// Crea una nueva cartera generando un nuevo par de claves ed25519.
    pub fn new() -> Result<Self, WalletError> {
        let mut csprng = OsRng{};
        let keypair = SigningKey::generate(&mut csprng);
        let pub_key = keypair.verifying_key();
        let pub_key_hash = Self::hash_pub_key(pub_key.as_bytes());
        let address = Self::address_from_pub_key_hash(&pub_key_hash);
        Ok(Wallet { keypair, pub_key, address, pub_key_hash })
    }

    /// Recrea una cartera a partir de una clave privada hexadecimal.
    /// Retorna un error `WalletError::InvalidPrivateKey` si la clave no es válida.
    pub fn from_private_key(private_key_hex: &str) -> Result<Self, WalletError> {
        let pk_bytes = hex::decode(private_key_hex)?; // Utiliza FromHexError
        let secret_key_array: [u8; SECRET_KEY_LENGTH] = pk_bytes
            .try_into()
            .map_err(|_| WalletError::InvalidPrivateKey)?;
        let keypair = SigningKey::from_bytes(&secret_key_array);
        let pub_key = keypair.verifying_key();
        let pub_key_hash = Self::hash_pub_key(pub_key.as_bytes());
        let address = Self::address_from_pub_key_hash(&pub_key_hash);
        Ok(Wallet { keypair, pub_key, address, pub_key_hash })
    }

    /// Genera un hash de 256 bits de la clave pública (estilo P2PKH).
    /// Este es el hash utilizado para derivar la dirección.
    pub fn hash_pub_key(pub_key_bytes: &[u8]) -> Vec<u8> {
        let mut hasher = Sha256::new();
        hasher.update(pub_key_bytes);
        hasher.finalize().to_vec()
    }

    /// Genera una dirección legible a partir de un hash de clave pública,
    /// añadiendo el prefijo `ADDRESS_PREFIX`.
    fn address_from_pub_key_hash(hash: &[u8]) -> String {
        format!("{}{}", ADDRESS_PREFIX, hex::encode(hash))
    }

    /// **Método de creación de transacciones completamente reescrito para SegWit.**
    ///
    /// Este método selecciona UTXOs disponibles, construye las entradas y salidas de la transacción,
    /// y luego firma las entradas siguiendo la lógica SegWit (BIP-143) para generar el 'witness'.
    ///
    /// # Argumentos
    /// - `recipient_address`: La dirección del destinatario de la transacción.
    /// - `amount`: El monto a enviar al destinatario.
    /// - `fee`: La tarifa de la transacción.
    /// - `available_utxos`: Un mapa de UTXOs disponibles, donde la clave es "txid:output_index"
    ///   y el valor es el `TxOutput` correspondiente.
    ///
    /// # Retorna
    /// Un `Result` que contiene la `Transaction` firmada o un `WalletError` si ocurre un problema.
    pub fn create_transaction(
        &self,
        recipient_address: String,
        amount: f64,
        fee: f64,
        available_utxos: HashMap<String, TxOutput>,
    ) -> Result<Transaction, WalletError> {
        let total_needed = amount + fee;

        // Script de bloqueo esperado para las UTXOs de esta cartera (P2PKH)
        let my_script_pub_key = Script::new_p2pkh(&self.pub_key_hash);

        // 1. Seleccionar UTXOs suficientes para cubrir el gasto
        let mut inputs_to_use = Vec::new();
        let mut utxos_to_spend = Vec::new();
        let mut total_gathered = 0.0;

        for (utxo_key, utxo) in available_utxos {
            // Solo considerar UTXOs que pertenezcan a esta cartera (comparando el script de bloqueo)
            if utxo.script_pub_key == my_script_pub_key {
                total_gathered += utxo.amount;
                let key_parts: Vec<&str> = utxo_key.split(':').collect();
                // Asegurar que el formato de la clave UTXO es correcto
                if key_parts.len() != 2 {
                    continue; // Saltar UTXOs con formato de clave inválido
                }
                inputs_to_use.push(TxInput {
                    previous_txid: key_parts[0].to_string(),
                    previous_output_index: key_parts[1].parse()?, // Utiliza FromParseIntError
                    script_sig: Script::default(), // Vacío para SegWit
                    sequence: u32::MAX, // Valor común para entradas finales
                });
                utxos_to_spend.push(utxo);
                if total_gathered >= total_needed {
                    break; // Hemos reunido suficientes fondos
                }
            }
        }

        if total_gathered < total_needed {
            return Err(WalletError::InsufficientFunds { needed: total_needed, available: total_gathered });
        }
        if inputs_to_use.is_empty() {
            return Err(WalletError::NoUtxosFoundForWallet);
        }

        // 2. Crear las salidas de la transacción
        let mut outputs = Vec::new();

        // Salida para el destinatario
        let recipient_pkh_hex = recipient_address.strip_prefix(ADDRESS_PREFIX)
            .unwrap_or(&recipient_address); // Quitar prefijo si existe
        let recipient_pkh = hex::decode(recipient_pkh_hex)
            .map_err(|e| WalletError::InvalidRecipientAddress(format!("Error al decodificar hash de dirección: {}", e)))?;
        
        outputs.push(TxOutput {
            amount,
            script_pub_key: Script::new_p2pkh(&recipient_pkh),
        });

        // Salida para el cambio, si es necesario y supera el umbral de polvo
        let change = total_gathered - total_needed;
        if change > DUST_THRESHOLD {
            outputs.push(TxOutput {
                amount: change,
                script_pub_key: my_script_pub_key.clone(),
            });
        }
        
        // 3. Crear la transacción "legacy" sin el campo witness aún poblado
        // Esta estructura es temporal para calcular los hashes de firma.
        let mut tx = Transaction::new_legacy(inputs_to_use, outputs);

        // 4. Firmar cada entrada de la transacción y crear el 'witness'
        // La lógica de firma sigue BIP-143.
        let mut witness_data = Vec::with_capacity(tx.inputs.len());
        for i in 0..tx.inputs.len() {
            let utxo_to_sign = &utxos_to_spend[i];
            
            // Generar los datos que serán firmados (message digest para el sig_hash)
            // Esto incluye partes de la transacción, el script_pub_key del UTXO gastado
            // y su monto, para prevenir ataques de repetición y mejorar la seguridad.
            let data_to_sign = tx.to_bytes_for_signing(i, &utxo_to_sign.script_pub_key, utxo_to_sign.amount)
                .map_err(|e| WalletError::SigningError(format!("Error al preparar datos para firma: {}", e)))?;
            
            // Firmar los datos con la clave privada de la cartera
            let signature = self.keypair.sign(&data_to_sign);
            
            // La pila del testigo para una transacción P2PKH SegWit es [firma, clave_pública]
            let witness_stack = vec![
                signature.to_bytes().to_vec(), // La firma DER
                self.pub_key.as_bytes().to_vec(), // La clave pública
            ];
            witness_data.push(TxWitness { stack: witness_stack });
        }
        
        // Adjuntar los datos del testigo a la transacción
        tx.witness = witness_data;
        
        // 5. Recalcular los hashes (txid y wtxid) ahora que el testigo está adjunto.
        // El txid se calcula sin el testigo, mientras que el wtxid lo incluye.
        tx.recalculate_hashes();
        
        Ok(tx)
    }
    
    /// Verifica una firma usando una clave pública, un mensaje y la firma.
    /// Retorna `true` si la firma es válida, `false` en caso contrario.
    pub fn verify_signature(public_key_bytes: &[u8], message: &[u8], signature_bytes: &[u8]) -> bool {
        let pub_key = match VerifyingKey::try_from(public_key_bytes) {
            Ok(pk) => pk,
            Err(_) => return false,
        };
        let signature = match Signature::try_from(signature_bytes) {
            Ok(sig) => sig,
            Err(_) => return false,
        };
        pub_key.verify(message, &signature).is_ok()
    }

    /// Retorna la dirección P2PKH de la cartera.
    pub fn get_address(&self) -> &str { &self.address }

    /// Exporta la clave privada de la cartera en formato hexadecimal.
    pub fn export_private_key(&self) -> String { hex::encode(self.keypair.to_bytes()) }
    
    /// Retorna la clave pública de la cartera en formato hexadecimal.
    pub fn get_public_key_hex(&self) -> String { hex::encode(self.pub_key.as_bytes()) }
}