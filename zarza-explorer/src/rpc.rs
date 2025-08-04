//! # Cliente RPC
//!
//! Este módulo contiene toda la lógica para comunicarse con el demonio de Zarza
//! a través de su API JSON-RPC.

use crate::AppState;
use actix_web::web;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tera::Context; 
use tokio::time::{sleep, Duration};
// Importar directamente las estructuras de zarza-consensus
use zarza_consensus::block::Block; 
use zarza_consensus::transaction::Transaction; 
// ELIMINADAS: Script, TxInput, TxOutput, TxWitness
// ELIMINADAS: BalanceInfo, TransactionStatus
use hex; 
// ELIMINADAS: info, error, debug. Solo se usa `log::warn` si el log level es lo suficientemente bajo.

// --- Estructuras de Datos para el Explorador ---

// Para BlockchainInfo, sigue siendo útil una struct específica si no la devuelve tal cual el daemon
#[derive(Debug, Serialize, Deserialize)] // AÑADIDO: Derive para Serialize y Deserialize
pub struct BlockchainInfo {
    pub height: u64,
    pub last_block_hash: String,
    pub difficulty: f64,
    pub mempool_size: usize, // CORREGIDO: Eliminado el 'pub' duplicado
}

// Para la vista de AddressInfo, sigue siendo un stub por ahora.
#[derive(Debug, Serialize, Deserialize)]
pub struct AddressInfo {
    pub address: String,
    pub balance: f64, 
}

// Estructura para mostrar información de Bloque en el explorador
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct BlockDisplayInfo {
    pub header: BlockHeaderDisplayInfo,
    pub transactions: Vec<Transaction>, 
    pub weight_kb: f64, 
    pub miner_address: Option<String>, 
}

// Auxiliar para BlockDisplayInfo para evitar duplicar BlockHeader
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct BlockHeaderDisplayInfo {
    pub index: u64,
    pub hash: String,
    pub previous_hash: String,
    pub timestamp: i64,
    pub nonce: u64,
    pub merkle_root: String,
}

// Estructuras de Display para la página de transacciones
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TransactionDisplayInfo {
    pub txid: String,
    pub wtxid: String,
    pub version: u32,
    pub lock_time: u32,
    pub block_height: u64, 
    pub is_coinbase: bool,
    pub inputs: Vec<InputDisplayInfo>,
    pub outputs: Vec<OutputDisplayInfo>,
    pub total_input_value: f64,
    pub total_output_value: f64,
    pub fee: f64,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct InputDisplayInfo {
    pub previous_txid: String,
    pub previous_output_index: u32,
    pub script_sig_hex: String,
    pub sequence: u32,
    pub witness_stack_hex: Vec<String>, 
    pub source_address: Option<String>, 
    pub amount: Option<f64>, 
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct OutputDisplayInfo {
    pub amount: f64,
    pub script_pub_key_hex: String, 
    pub address: Option<String>, 
}


// --- Funciones de Llamada RPC ---

/// Función genérica para realizar una llamada JSON-RPC.
pub async fn rpc_call<T: for<'de> Deserialize<'de>>(
    node_url: &str,
    client: &reqwest::Client,
    method: &str,
    params: serde_json::Value,
) -> Result<T, Box<dyn std::error::Error + Send + Sync>> {
    let response = client
        .post(node_url)
        .json(&serde_json::json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
            "id": 1
        }))
        .send()
        .await?
        .json::<serde_json::Value>()
        .await?;

    if let Some(error) = response.get("error") {
        return Err(error.to_string().into());
    }
    
    let result = serde_json::from_value(response["result"].clone())?;
    Ok(result)
}

// --- Funciones de Lógica de Negocio del Explorador ---

/// Función auxiliar para convertir Block a BlockDisplayInfo
fn create_block_display_info(block: Block) -> BlockDisplayInfo {
    let weight_kb = (block.get_weight() as f64) / 1024.0;
    
    let miner_address = if !block.transactions.is_empty() && block.transactions[0].is_coinbase() {
        block.transactions[0].outputs.get(0)
            .and_then(|output| {
                let script_bytes = &output.script_pub_key.0;
                if hex::encode(script_bytes).starts_with(&hex::encode(b"p2pkh:")) {
                    let pkh_hex_part = &hex::encode(script_bytes)[hex::encode(b"p2pkh:").len()..];
                    Some(format!("ZRZ{}", pkh_hex_part))
                } else {
                    None
                }
            })
    } else {
        None
    };

    BlockDisplayInfo {
        header: BlockHeaderDisplayInfo {
            index: block.header.index,
            hash: block.header.hash,
            previous_hash: block.header.previous_hash,
            timestamp: block.header.timestamp,
            nonce: block.header.nonce,
            merkle_root: block.header.merkle_root,
        },
        transactions: block.transactions,
        weight_kb,
        miner_address,
    }
}


pub async fn get_blockchain_info(data: &web::Data<AppState>) -> Result<BlockchainInfo, Box<dyn std::error::Error + Send + Sync>> {
    rpc_call(&data.node_url, &data.rpc_client, "get_blockchain_info", serde_json::Value::Null).await
}

pub async fn get_latest_blocks(data: &web::Data<AppState>, count: u64) -> Result<Vec<BlockDisplayInfo>, Box<dyn std::error::Error + Send + Sync>> {
    let blocks: Vec<Block> = rpc_call(&data.node_url, &data.rpc_client, "get_latest_blocks", serde_json::json!([{"count": count}])).await?;
    Ok(blocks.into_iter().map(create_block_display_info).collect())
}

pub async fn get_block(data: &web::Data<AppState>, hash: &str) -> Result<BlockDisplayInfo, Box<dyn std::error::Error + Send + Sync>> {
    let block: Block = rpc_call(&data.node_url, &data.rpc_client, "get_block_by_hash", serde_json::json!([{"hash": hash}])).await?;
    Ok(create_block_display_info(block))
}

pub async fn get_transaction(data: &web::Data<AppState>, txid: &str) -> Result<TransactionDisplayInfo, Box<dyn std::error::Error + Send + Sync>> {
    rpc_call(&data.node_url, &data.rpc_client, "get_transaction_by_id", serde_json::json!([{"id": txid}])).await
}


pub async fn get_address_info(data: &web::Data<AppState>, address: &str) -> Result<AddressInfo, Box<dyn std::error::Error + Send + Sync>> {
    rpc_call(&data.node_url, &data.rpc_client, "get_address_info", serde_json::json!([{"address": address}])).await
}

/// Esta función se ejecuta en segundo segundo plano y sondea al daemon en busca de nuevos bloques.
/// Cuando encuentra uno, se lo notifica al `Broadcaster` para que lo envíe por WebSocket.
pub async fn poll_new_blocks(data: web::Data<AppState>) {
    let last_known_height = Arc::new(AtomicU64::new(0));
    
    loop {
        sleep(Duration::from_secs(2)).await;

        if let Ok(info) = get_blockchain_info(&data).await {
            let current_height = info.height;
            let last_height = last_known_height.load(Ordering::Relaxed);

            if current_height > last_height {
                log::info!("Nuevo bloque detectado! Altura: {}", current_height);
                if let Ok(block_display_info) = get_block(&data, &info.last_block_hash).await { 
                    if let Ok(json_block_data) = serde_json::to_string(&block_display_info) { 
                        data.broadcaster.do_send(crate::ws_server::NewBlockMessage { block_data_json: json_block_data }); 
                    } else {
                        log::error!("Error al serializar BlockDisplayInfo para WebSocket.");
                    }
                } else {
                    log::warn!("Error al obtener el último bloque {} para el explorador (RPC podría no estar listo).", info.last_block_hash); // CAMBIO
                }
                last_known_height.store(current_height, Ordering::Relaxed);
            }
        } else {
            log::warn!("No se pudo obtener la información de la blockchain del daemon. Asegúrate de que está funcionando.");
        }
    }
}