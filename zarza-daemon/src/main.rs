//! # Zarza Daemon v3.0 - Persistencia con Sled
//!
//! El demonio ahora utiliza la `Blockchain` respaldada por una base de datos.
//! La lógica de persistencia se ha eliminado de aquí, ya que el motor de consenso
//! y `sled` se encargan de ello de forma transparente y segura.

use std::error::Error as StdError;
use std::sync::Arc;
use tokio::sync::{Mutex, broadcast};
use log::{info, warn, error, debug};
use config::Config;
// Eliminado TransactionStatus y BalanceInfo de aquí si solo se usan en los RPC handlers
use zarza_consensus::blockchain::{Blockchain, BlockchainError, BalanceInfo, TransactionStatus}; 
// Eliminado TxOutput y HashMap de aquí si solo se usan en otros módulos
use zarza_consensus::transaction::Transaction; 
use zarza_consensus::block::Block;
use zarza_network::p2p::P2PNode;
use zarza_network::messages::NetworkMessage;
use warp::{Filter, Rejection, Reply};
use serde::{Deserialize, Serialize};
use serde_json::json;
// Eliminado HashMap de aquí
// use std::collections::HashMap;
use thiserror::Error;
use pretty_env_logger::env_logger;

// --- ESTRUCTURAS DE ERROR Y ESTADO DE LA APLICACIÓN ---

#[derive(Error, Debug)]
pub enum DaemonError {
    #[error("Error de configuración: {0}")]
    Config(#[from] config::ConfigError),
    #[error("Error de persistencia: {0}")]
    Persistence(#[from] std::io::Error),
    #[error("Error de serialización/deserialización: {0}")]
    Serialization(#[from] serde_json::Error),
    #[error("Error en la capa de red: {0}")]
    Network(String),
    #[error("Error en el servidor RPC: {0}")]
    Rpc(String),
    #[error("Error interno del núcleo de consenso: {0}")]
    Consensus(#[from] BlockchainError),
    #[error("Error al inicializar el nodo P2P")]
    P2PInitialization(Box<dyn StdError + Send + Sync>),
}

pub struct AppState {
    pub blockchain: Arc<Mutex<Blockchain>>,
    pub p2p_node: Arc<P2PNode>,
    pub rpc_port: u16,
}

#[derive(Deserialize, Debug)] struct RpcRequest { jsonrpc: String, id: serde_json::Value, method: String, params: serde_json::Value }
#[derive(Serialize, Debug)] struct RpcResponse<T: Serialize> { jsonrpc: String, id: serde_json::Value, result: T }
#[derive(Serialize, Debug)] struct RpcErrorResponse { jsonrpc: String, id: serde_json::Value, error: RpcError }
#[derive(Serialize, Debug)] struct RpcError { code: i32, message: String }

// --- PUNTO DE ENTRADA PRINCIPAL Y ORQUESTACIÓN ---

#[tokio::main]
async fn main() -> Result<(), DaemonError> {
    env_logger::init_from_env(env_logger::Env::new().default_filter_or("debug"));
    info!("🚀 Iniciando Zarza Daemon v3.0 (Persistencia con Sled)...");
    
    let settings = Config::builder()
        .add_source(config::File::with_name("config/config"))
        .build()?;

    let blockchain = Blockchain::load_or_create(&settings)?;
    let blockchain = Arc::new(Mutex::new(blockchain));

    let (shutdown_tx, shutdown_rx) = broadcast::channel(1);

    let p2p_node = Arc::new(
        P2PNode::new(&settings, blockchain.clone())
            .await
            .map_err(DaemonError::P2PInitialization)?
    );
    
    let app_state = Arc::new(AppState {
        blockchain: blockchain.clone(),
        p2p_node: p2p_node.clone(),
        rpc_port: settings.get::<i64>("network.rpc_port")? as u16,
    });
    
    let rpc_handle = tokio::spawn(run_rpc_server(app_state.clone(), shutdown_rx.resubscribe()));
    let p2p_handle = tokio::spawn(run_p2p_node(p2p_node, shutdown_rx));

    info!("✅ Demonio Zarza completamente inicializado y en funcionamiento.");
    info!("Presiona Ctrl-C para apagar.");

    tokio::signal::ctrl_c().await?;
    warn!("🚨 ¡Señal de interrupción (Ctrl-C) recibida! Apagando...");
    
    let _ = shutdown_tx.send(());

    let (rpc_res, p2p_res) = tokio::join!(rpc_handle, p2p_handle);
    
    if let Err(e) = rpc_res { error!("El servidor RPC terminó con un error: {:?}", e); }
    if let Err(e) = p2p_res { error!("El nodo P2P terminó con un error: {:?}", e); }

    info!("👋 Apagado completado. ¡Hasta la próxima!");
    Ok(())
}

async fn run_rpc_server(state: Arc<AppState>, mut shutdown_rx: broadcast::Receiver<()>) -> Result<(), DaemonError> {
    let rpc_port = state.rpc_port;
    let rpc_filter = warp::path("rpc")
        .and(warp::post())
        .and(warp::body::json())
        .and(with_state(state))
        .and_then(handle_rpc_request)
        .recover(handle_rejection);
    
    let (addr, server) = warp::serve(rpc_filter)
        .bind_with_graceful_shutdown(([127, 0, 0, 1], rpc_port), async move {
            shutdown_rx.recv().await.ok();
        });

    info!("🔌 Servidor RPC escuchando en http://{}", addr);
    server.await;
    Ok(())
}

async fn run_p2p_node(p2p_node: Arc<P2PNode>, mut shutdown_rx: broadcast::Receiver<()>) -> Result<(), DaemonError> {
    tokio::select! {
        res = p2p_node.start() => {
            if let Err(e) = res { return Err(DaemonError::Network(format!("El nodo P2P falló: {}", e))); }
        },
        _ = shutdown_rx.recv() => {
            info!("Señal de apagado recibida en el nodo P2P.");
        }
    }
    Ok(())
}

fn with_state(state: Arc<AppState>) -> impl Filter<Extract = (Arc<AppState>,), Error = std::convert::Infallible> + Clone {
    warp::any().map(move || state.clone())
}

async fn handle_rpc_request(req: RpcRequest, state: Arc<AppState>) -> Result<impl warp::Reply, warp::Rejection> {
    debug!("[RPC] Procesando método '{}'", req.method);
    let response = match req.method.as_str() {
        "get_blockchain_info" => get_blockchain_info(state.blockchain.clone()).await,
        "submit_block" => submit_block(state.blockchain.clone(), req.params).await,
        "send_raw_transaction" => send_raw_transaction(state.clone(), req.params).await,
        "get_balance" => get_balance(state.blockchain.clone(), req.params).await, 
        "get_block_template" => get_block_template(state.blockchain.clone(), req.params).await,
        "get_latest_blocks" => get_latest_blocks(state.blockchain.clone(), req.params).await,
        "get_block_by_hash" => get_block_by_hash(state.blockchain.clone(), req.params).await,
        "get_transaction_by_id" => get_transaction_by_id(state.blockchain.clone(), req.params).await, // Implementado
        "get_address_info" => get_address_info(state.blockchain.clone(), req.params).await,
        "get_utxos_by_address" => get_utxos_by_address(state.blockchain.clone(), req.params).await, 
        "get_transaction_status" => get_transaction_status(state.blockchain.clone(), req.params).await, 
        _ => {
            error!("[RPC Error] Método no encontrado: {}", req.method);
            Err(RpcError { code: -32601, message: "Method not found".to_string() })
        },
    };
    match response {
        Ok(result) => {
            debug!("[RPC] Respuesta OK para método '{}'", req.method);
            Ok(warp::reply::json(&RpcResponse { jsonrpc: "2.0".to_string(), id: req.id, result, }))
        },
        Err(error) => {
            error!("[RPC Error] Respuesta de error para método '{}': {:?}", req.method, error);
            Ok(warp::reply::json(&RpcErrorResponse { jsonrpc: "2.0".to_string(), id: req.id, error, }))
        },
    }
}

async fn handle_rejection(err: Rejection) -> Result<impl Reply, Rejection> {
    if err.is_not_found() {
        warn!("[RPC Rejection] Ruta no encontrada.");
        Ok(warp::reply::with_status(
            warp::reply::json(&RpcErrorResponse { 
                jsonrpc: "2.0".to_string(), 
                id: serde_json::Value::Null, 
                error: RpcError { code: -32601, message: "RPC method or path not found".to_string() } 
            }),
            warp::http::StatusCode::NOT_FOUND,
        ))
    } else if let Some(e) = err.find::<warp::reject::MethodNotAllowed>() {
        warn!("[RPC Rejection] Método HTTP no permitido: {:?}", e);
        Ok(warp::reply::with_status(
            warp::reply::json(&RpcErrorResponse { 
                jsonrpc: "2.0".to_string(), 
                id: serde_json::Value::Null, 
                error: RpcError { code: -32600, message: "Method not allowed".to_string() } 
            }),
            warp::http::StatusCode::METHOD_NOT_ALLOWED,
        ))
    } else if let Some(e) = err.find::<warp::filters::body::BodyDeserializeError>() {
        warn!("[RPC Rejection] Error al deserializar cuerpo de la petición (JSON inválido?): {:?}", e);
        Ok(warp::reply::with_status(
            warp::reply::json(&RpcErrorResponse { 
                jsonrpc: "2.0".to_string(), 
                id: serde_json::Value::Null, 
                error: RpcError { code: -32700, message: format!("Parse error: Invalid JSON or malformed body: {}", e.to_string()) } 
            }),
            warp::http::StatusCode::BAD_REQUEST,
        ))
    } else if let Some(e) = err.find::<warp::reject::PayloadTooLarge>() {
        warn!("[RPC Rejection] Payload demasiado grande: {:?}", e);
        Ok(warp::reply::with_status(
            warp::reply::json(&RpcErrorResponse { 
                jsonrpc: "2.0".to_string(), 
                id: serde_json::Value::Null, 
                error: RpcError { code: -32700, message: "Request payload too large".to_string() } 
            }),
            warp::http::StatusCode::PAYLOAD_TOO_LARGE,
        ))
    } else {
        error!("[RPC Rejection] Rechazo no manejado: {:?}", err);
        Ok(warp::reply::with_status(
            warp::reply::json(&RpcErrorResponse { 
                jsonrpc: "2.0".to_string(), 
                id: serde_json::Value::Null, 
                error: RpcError { code: -32000, message: "Internal server error or unhandled rejection".to_string() } 
            }),
            warp::http::StatusCode::INTERNAL_SERVER_ERROR,
        ))
    }
}


async fn get_blockchain_info(bc: Arc<Mutex<Blockchain>>) -> Result<serde_json::Value, RpcError> {
    debug!("[RPC] Entrando a get_blockchain_info");
    let blockchain = bc.lock().await;
    let last_block = blockchain.get_last_block().map_err(|e| RpcError { code: -32000, message: e.to_string() })?;
    debug!("[RPC] get_blockchain_info: Info obtenida para altura {}", last_block.header.index);
    Ok(json!({ "height": last_block.header.index, "last_block_hash": last_block.header.hash, "difficulty": blockchain.difficulty, "mempool_size": blockchain.current_transactions.len() }))
}

async fn submit_block(bc: Arc<Mutex<Blockchain>>, params: serde_json::Value) -> Result<serde_json::Value, RpcError> {
    debug!("[RPC] Entrando a submit_block");
    let block: Block = serde_json::from_value(params[0].clone()).map_err(|e| RpcError { code: -32602, message: e.to_string() })?;
    let mut blockchain = bc.lock().await;
    match blockchain.add_block(block) {
        Ok(_) => {
            debug!("[RPC] Bloque aceptado.");
            Ok(json!({"status": "accepted"}))
        },
        Err(e) => { 
            warn!("[RPC] Bloque rechazado: {}", e); 
            Err(RpcError { code: -32000, message: format!("Bloque rechazado: {}", e) }) 
        }
    }
}

async fn send_raw_transaction(state: Arc<AppState>, params: serde_json::Value) -> Result<serde_json::Value, RpcError> {
    debug!("[RPC] Entrando a send_raw_transaction");
    let tx: Transaction = serde_json::from_value(params[0].clone()).map_err(|e| RpcError { code: -32602, message: e.to_string() })?;
    let tx_id = tx.txid.clone();
    let mut blockchain = state.blockchain.lock().await;
    blockchain.current_transactions.push(tx.clone());
    let broadcast_msg = NetworkMessage::Tx(Box::new(tx));
    if state.p2p_node.get_broadcast_sender().send(broadcast_msg).is_err() { warn!("No hay peers conectados para propagar la transacción {}", tx_id); }
    info!("Transacción {} añadida al mempool y propagada.", tx_id);
    debug!("[RPC] Saliendo de send_raw_transaction: {}", tx_id);
    Ok(json!({ "txid": tx_id, "status": "propagated" }))
}

#[derive(Deserialize, Debug)]
struct GetBalanceParams { address: String }
async fn get_balance(bc: Arc<Mutex<Blockchain>>, params: serde_json::Value) -> Result<serde_json::Value, RpcError> {
    debug!("[RPC] Entrando a get_balance con params: {:?}", params);
    let params: GetBalanceParams = serde_json::from_value(params[0].clone()).map_err(|e| {
        error!("[RPC Error] Error al parsear parámetros de get_balance: {}", e);
        RpcError { code: -32602, message: e.to_string() }
    })?;
    debug!("[RPC] Parámetros de get_balance parseados: {:?}", params);
    let blockchain = bc.lock().await;
    debug!("[RPC] Blockchain lock adquirido para get_balance.");
    let balance_info: BalanceInfo = blockchain.get_balance(&params.address).map_err(|e| {
        error!("[RPC Error] Error al obtener balance de la blockchain: {}", e);
        RpcError { code: -32000, message: e.to_string() }
    })?;
    debug!("[RPC] BalanceInfo obtenido: {:?} para dirección {}", balance_info, params.address);
    let response_json = serde_json::to_value(balance_info).map_err(|e| {
        error!("[RPC Error] Error al serializar BalanceInfo: {}", e);
        RpcError { code: -32000, message: format!("Error de serialización de BalanceInfo: {}", e) }
    })?;
    debug!("[RPC] JSON de respuesta creado para get_balance: {:?}", response_json);
    Ok(response_json)
}

#[derive(Deserialize, Debug)]
struct GetUtxosByAddressParams { address: String }
async fn get_utxos_by_address(bc: Arc<Mutex<Blockchain>>, params: serde_json::Value) -> Result<serde_json::Value, RpcError> {
    debug!("[RPC] Entrando a get_utxos_by_address con params: {:?}", params);
    let params: GetUtxosByAddressParams = serde_json::from_value(params[0].clone()).map_err(|e| {
        error!("[RPC Error] Error al parsear parámetros de get_utxos_by_address: {}", e);
        RpcError { code: -32602, message: e.to_string() }
    })?;
    debug!("[RPC] Parámetros de get_utxos_by_address parseados: {:?}", params);

    let blockchain = bc.lock().await;
    debug!("[RPC] Blockchain lock adquirido para get_utxos_by_address.");
    
    let utxos = blockchain.get_spendable_utxos_by_address(&params.address).map_err(|e| {
        error!("[RPC Error] Error al obtener UTXOs de la blockchain para {}: {}", params.address, e);
        RpcError { code: -32000, message: e.to_string() }
    })?;
    
    debug!("[RPC] UTXOs obtenidas: {} para dirección {}", utxos.len(), params.address);
    let response_json = serde_json::to_value(utxos).map_err(|e| {
        error!("[RPC Error] Error al serializar UTXOs: {}", e);
        RpcError { code: -32000, message: format!("Error de serialización de UTXOs: {}", e) }
    })?;

    debug!("[RPC] JSON de respuesta creado para get_utxos_by_address: {:?}", response_json);
    Ok(response_json)
}

// NUEVO: RPC para obtener el estado de una transacción
#[derive(Deserialize, Debug)]
struct GetTransactionStatusParams { txid: String }
async fn get_transaction_status(bc: Arc<Mutex<Blockchain>>, params: serde_json::Value) -> Result<serde_json::Value, RpcError> {
    debug!("[RPC] Entrando a get_transaction_status con params: {:?}", params);
    let params: GetTransactionStatusParams = serde_json::from_value(params[0].clone()).map_err(|e| {
        error!("[RPC Error] Error al parsear parámetros de get_transaction_status: {}", e);
        RpcError { code: -32602, message: e.to_string() }
    })?;
    debug!("[RPC] Parámetros de get_transaction_status parseados: {:?}", params);

    let blockchain = bc.lock().await;
    debug!("[RPC] Blockchain lock adquirido para get_transaction_status.");
    
    let status = blockchain.get_transaction_status(&params.txid).map_err(|e| {
        error!("[RPC Error] Error al obtener el estado de la transacción {}: {}", params.txid, e);
        RpcError { code: -32000, message: e.to_string() }
    })?;
    
    debug!("[RPC] Estado de la transacción {} obtenido: {:?}", params.txid, status);
    let response_json = serde_json::to_value(status).map_err(|e| {
        error!("[RPC Error] Error al serializar el estado de la transacción: {}", e);
        RpcError { code: -32000, message: format!("Error de serialización del estado: {}", e) }
    })?;

    debug!("[RPC] JSON de respuesta creado para get_transaction_status: {:?}", response_json);
    Ok(response_json)
}

#[derive(Deserialize, Debug)] struct GetBlockTemplateParams { mining_address: String }
async fn get_block_template(bc: Arc<Mutex<Blockchain>>, params: serde_json::Value) -> Result<serde_json::Value, RpcError> {
    debug!("[RPC] Entrando a get_block_template con params: {:?}", params);
    let params: GetBlockTemplateParams = serde_json::from_value(params[0].clone()).map_err(|e| {
        error!("[RPC Error] Error al parsear parámetros de get_block_template: {}", e);
        RpcError { code: -32602, message: e.to_string() }
    })?;
    debug!("[RPC] Parámetros de get_block_template parseados: {:?}", params);
    let blockchain = bc.lock().await;
    debug!("[RPC] Blockchain lock adquirido para get_block_template.");
    let parent_block = blockchain.get_last_block().map_err(|e| {
        error!("[RPC Error] Error al obtener el último bloque para template: {}", e);
        RpcError { code: -32010, message: e.to_string() }
    })?;
    debug!("[RPC] Último bloque obtenido: {}", parent_block.header.index);
    let height = parent_block.header.index + 1;
    let subsidy = blockchain.calculate_block_subsidy(height);
    let total_reward = subsidy;
    let coinbase_tx = Transaction::new_coinbase(&params.mining_address, total_reward, height)
        .map_err(|e| {
            error!("[RPC Error] Error al crear coinbase para template: {}", e);
            RpcError { code: -32000, message: format!("Error al crear coinbase: {}", e) }
        })?;
    debug!("[RPC] Coinbase creada para template.");
    let mut transactions_to_include = blockchain.current_transactions.clone();
    transactions_to_include.insert(0, coinbase_tx);
    let merkle_root = Block::calculate_merkle_root_from_txs(&transactions_to_include);
    debug!("[RPC] Merkle root calculado para template.");
    let template = json!({ "height": height, "previous_hash": parent_block.header.hash, "merkle_root": merkle_root, "target": Block::calculate_target(blockchain.difficulty), "transactions": transactions_to_include });
    debug!("[RPC] JSON de template de bloque creado.");
    Ok(template)
}

#[derive(Deserialize, Debug)] struct GetLatestBlocksParams { count: usize }
async fn get_latest_blocks(bc: Arc<Mutex<Blockchain>>, params: serde_json::Value) -> Result<serde_json::Value, RpcError> {
    debug!("[RPC] Entrando a get_latest_blocks con params: {:?}", params);
    let params: GetLatestBlocksParams = serde_json::from_value(params[0].clone()).map_err(|e| {
        error!("[RPC Error] Error al parsear parámetros de get_latest_blocks: {}", e);
        RpcError { code: -32602, message: e.to_string() }
    })?;
    debug!("[RPC] Parámetros de get_latest_blocks parseados: {:?}", params);
    let blockchain = bc.lock().await;
    debug!("[RPC] Blockchain lock adquirido para get_latest_blocks.");
    let mut blocks = Vec::new();
    let mut current_hash = blockchain.tip.clone();
    debug!("[RPC] Comenzando a obtener bloques desde tip: {}", current_hash);
    for i in 0..params.count {
        match blockchain.get_block_by_hash(&current_hash) {
            Ok(Some(block)) => {
                debug!("[RPC] Bloque #{} ({}) obtenido.", block.header.index, &block.header.hash[..8]);
                current_hash = block.header.previous_hash.clone();
                blocks.push(block);
                if current_hash == "0".repeat(64) { break; }
            },
            Ok(None) => {
                debug!("[RPC] No se encontró más bloques en la altura {}. Deteniendo.", i);
                break;
            },
            Err(e) => {
                error!("[RPC Error] Error al obtener bloque por hash en get_latest_blocks: {}", e);
                return Err(RpcError { code: -32000, message: format!("Error al obtener bloque por hash: {}", e) });
            }
        }
    }
    debug!("[RPC] Bloques obtenidos. Intentando serializar a JSON.");
    Ok(serde_json::to_value(blocks).map_err(|e| {
        error!("[RPC Error] Error de serialización de bloques: {}", e);
        RpcError { code: -32000, message: format!("Error de serialización: {}", e) }
    })?)
}

#[derive(Deserialize, Debug)] struct GetBlockByHashParams { hash: String }
async fn get_block_by_hash(bc: Arc<Mutex<Blockchain>>, params: serde_json::Value) -> Result<serde_json::Value, RpcError> {
    debug!("[RPC] Entrando a get_block_by_hash con params: {:?}", params);
    let params: GetBlockByHashParams = serde_json::from_value(params[0].clone()).map_err(|e| {
        error!("[RPC Error] Error al parsear parámetros de get_block_by_hash: {}", e);
        RpcError { code: -32602, message: e.to_string() }
    })?;
    debug!("[RPC] Parámetros de get_block_by_hash parseados: {:?}", params);
    let blockchain = bc.lock().await;
    debug!("[RPC] Blockchain lock adquirido para get_block_by_hash.");
    if let Some(block) = blockchain.get_block_by_hash(&params.hash).map_err(|e| {
        error!("[RPC Error] Error al obtener bloque por hash de la blockchain: {}", e);
        RpcError { code: -32000, message: format!("Error al obtener bloque de la blockchain: {}", e) }
    })? {
        debug!("[RPC] Bloque encontrado. Intentando serializar.");
        Ok(serde_json::to_value(block).map_err(|e| {
            error!("[RPC Error] Error de serialización de bloque: {}", e);
            RpcError { code: -32000, message: format!("Error de serialización: {}", e) }
        })?)
    } else {
        debug!("[RPC] Bloque no encontrado.");
        Err(RpcError { code: -32004, message: "Bloque no encontrado por hash".to_string() })
    }
}

#[derive(Deserialize, Debug)] struct GetTransactionByIdParams { id: String }
async fn get_transaction_by_id(bc: Arc<Mutex<Blockchain>>, params: serde_json::Value) -> Result<serde_json::Value, RpcError> {
    debug!("[RPC] Entrando a get_transaction_by_id con params: {:?}", params);
    let params: GetTransactionByIdParams = serde_json::from_value(params[0].clone()).map_err(|e| {
        error!("[RPC Error] Error al parsear parámetros de get_transaction_by_id: {}", e);
        RpcError { code: -32602, message: e.to_string() }
    })?;
    debug!("[RPC] Parámetros de get_transaction_by_id parseados: {:?}", params);

    let blockchain = bc.lock().await;
    debug!("[RPC] Blockchain lock adquirido para get_transaction_by_id.");

    // CAMBIO: Llamar al método real de la blockchain para obtener la transacción completa
    match blockchain.get_transaction_by_id(&params.id).map_err(|e| {
        error!("[RPC Error] Error al obtener transacción por ID de la blockchain: {}", e);
        RpcError { code: -32000, message: format!("Error al obtener transacción: {}", e) }
    })? {
        Some((tx, block_height)) => {
            // Si la transacción se encuentra, devolverla junto con la altura de su bloque
            // Esto permitirá calcular las confirmaciones en el cliente
            debug!("[RPC] Transacción {} encontrada en bloque {}.", &tx.txid[..8], block_height);
            // Devolver un objeto JSON que contenga la transacción y la altura del bloque
            Ok(json!({ "transaction": tx, "block_height": block_height }))
        },
        None => {
            debug!("[RPC] Transacción {} no encontrada.", params.id);
            Err(RpcError { code: -32004, message: "Transacción no encontrada".to_string() })
        }
    }
}

// Eliminada la struct GetAddressInfoParams que causaba warning, y usando directamente Value
async fn get_address_info(_bc: Arc<Mutex<Blockchain>>, _params: serde_json::Value) -> Result<serde_json::Value, RpcError> { // CAMBIO EN FIRMA
    debug!("[RPC] Llamada a get_address_info (no implementada).");
    Err(RpcError { code: -32601, message: "get_address_info no está implementado para la DB".to_string() })
}
