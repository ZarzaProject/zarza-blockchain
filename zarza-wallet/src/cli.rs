use std::error::Error;
use zarza_consensus::wallet::{Wallet};
use clap::{Parser, Subcommand};
use reqwest::blocking::Client;
use serde_json::json;
use std::collections::HashMap;
// Eliminada la importación de 'Transaction' ya que no se usa directamente en cli.rs
use zarza_consensus::transaction::TxOutput; 
use zarza_consensus::block::Block;
// Importar BalanceInfo y TransactionStatus para poder deserializarlos
use zarza_consensus::blockchain::{BalanceInfo, TransactionStatus}; 


#[derive(Parser, Debug)]
#[command(name = "zarza-wallet")]
#[command(about = "Zarza Wallet CLI v2.0 (Soporte para SegWit)", long_about = None)]
enum Cli {
    /// Crea una nueva cartera.
    New,
    /// Comprueba el balance de una dirección.
    Balance {
        address: String,
    },
    /// Envía ZRZ a una dirección.
    Send {
        #[arg(short, long)] // Mantiene -f para 'from'
        from: String,
        #[arg(short, long)]
        to: String,
        #[arg(short, long)] // CAMBIO: Añadido #[arg(short, long)] para 'amount'
        amount: f64,
        #[arg(short, long)]
        key: String,
        #[arg(short = 'e', long, default_value_t = 0.0001)] // -e para 'fee'
        fee: f64,
    },
    /// Consulta el estado de una transacción por su ID.
    Status { // NUEVO COMANDO: Status
        txid: String,
    },
    /// Herramientas para explorar la blockchain.
    #[command(subcommand)]
    Explore(ExploreCommands),
}

#[derive(Subcommand, Debug)]
enum ExploreCommands {
    /// Muestra información general de la blockchain.
    Info,
    /// Busca y muestra un bloque por su HASH (la búsqueda por altura no está implementada aún).
    Block {
        hash: String, // CAMBIO: Ahora espera un hash, no una altura
    },
    /// Busca y muestra el ESTADO de una transacción por su ID (la búsqueda de la transacción completa no está implementada en el demonio).
    Tx {
        id: String,
    },
}

pub fn process_commands(_wallet: Wallet) -> Result<(), Box<dyn Error>> {
    let args = Cli::parse();
    let client = Client::new();
    let node_url = "http://localhost:18445/rpc"; // Asegúrate de que este sea el puerto correcto del demonio

    match args {
        Cli::New => {
            let wallet = Wallet::new()?;
            println!("=== Nueva Cartera Zarza (SegWit Activado) ===");
            println!("Dirección: {}", wallet.get_address());
            println!("Clave Privada (¡GUARDA ESTO EN SECRETO!): {}", wallet.export_private_key());
            println!("==================================================");
        },
        Cli::Balance { address } => {
            println!("Consultando balance para {}...", address);
            let response = client.post(node_url)
                // CAMBIO: Añadido "id": 1
                .json(&json!({"jsonrpc": "2.0", "method": "get_balance", "params": [{"address": address}], "id": 1}))
                .send()?;
            let rpc_response: serde_json::Value = response.json()?;
            if let Some(error) = rpc_response.get("error") {
                return Err(format!("Error del nodo: {}", error).into());
            }
            // MODIFICADO: Parsear BalanceInfo
            let balance_info: BalanceInfo = serde_json::from_value(rpc_response["result"].clone())?;
            println!("Balance (gastable): {} ZRZ", balance_info.spendable_balance);
            if balance_info.pending_balance > 0.0 { // Solo imprime si hay balance pendiente
                println!("Balance (pendiente de madurar): {} ZRZ", balance_info.pending_balance);
            }
        },
        Cli::Send { from, to, amount, key, fee } => {
            println!("Preparando transacción de {} ZRZ desde {} hacia {}...", amount, from, to);
            let sending_wallet = Wallet::from_private_key(&key)?;
            if sending_wallet.get_address() != from {
                return Err("La clave privada no corresponde a la dirección de origen.".into());
            }
            
            let utxos_request_params = json!([{"address": from}]);
            let response = client.post(node_url)
                // CAMBIO: Añadido "id": 1
                .json(&json!({"jsonrpc": "2.0", "method": "get_utxos_by_address", "params": utxos_request_params, "id": 1}))
                .send()?;
            
            let rpc_response: serde_json::Value = response.json()?;
            if let Some(error) = rpc_response.get("error") {
                return Err(format!("Error del nodo al obtener UTXOs: {}", error).into());
            }
            let utxos: HashMap<String, zarza_consensus::transaction::TxOutput> = serde_json::from_value(rpc_response["result"].clone())?;


            println!("Creando y firmando la transacción...");
            let tx = sending_wallet.create_transaction(to, amount, fee, utxos)?;

            println!("Enviando transacción a la red...");
            let response = client.post(node_url)
                // CAMBIO: Añadido "id": 1
                .json(&json!({"jsonrpc": "2.0", "method": "send_raw_transaction", "params": [tx.clone()], "id": 1 }))
                .send()?;
            
            let rpc_response: serde_json::Value = response.json()?;
            if let Some(error) = rpc_response.get("error") {
                return Err(format!("El nodo rechazó la transacción: {}", error).into());
            }
            
            println!("¡Transacción enviada con éxito! ID: {}", tx.txid);
            println!("Puedes consultar su estado con: zarza-wallet status {}", tx.txid); // Indicación de nuevo comando
        },
        Cli::Status { txid } => { // NUEVO COMANDO: Status
            println!("Consultando estado de transacción {}...", txid);
            let response = client.post(node_url)
                .json(&json!({"jsonrpc": "2.0", "method": "get_transaction_status", "params": [{"txid": txid}], "id": 1}))
                .send()?;
            let rpc_response: serde_json::Value = response.json()?;
            if let Some(error) = rpc_response.get("error") {
                return Err(format!("Error del nodo al consultar estado: {}", error).into());
            }
            // Deserializar el enum TransactionStatus
            let status: TransactionStatus = serde_json::from_value(rpc_response["result"].clone())?;
            match status {
                TransactionStatus::Pending => println!("Estado: Pendiente (en el mempool)."),
                TransactionStatus::Confirmed { block_hash, block_height, confirmations } => {
                    println!("Estado: Confirmada.");
                    println!("  Bloque: {} (altura {})", &block_hash[..8], block_height);
                    println!("  Confirmaciones: {}", confirmations);
                },
                TransactionStatus::NotFound => println!("Estado: No encontrada (podría no haber sido propagada o fue rechazada)."),
            }
        },
        Cli::Explore(command) => {
            match command {
                ExploreCommands::Info => {
                    println!("--- Información de la Blockchain de Zarza ---");
                    let response = client.post(node_url)
                        // CAMBIO: Añadido "id": 1
                        .json(&json!({"jsonrpc": "2.0", "method": "get_blockchain_info", "id": 1}))
                        .send()?;
                    let rpc_response: serde_json::Value = response.json()?; // CAMBIO: Usar rpc_response aquí
                    if let Some(error) = rpc_response.get("error") {
                        return Err(format!("Error del nodo: {}", error).into());
                    }
                    let info: serde_json::Value = serde_json::from_value(rpc_response["result"].clone())?;
                    println!("{:#?}", info);
                },
                ExploreCommands::Block { hash } => { // Espera un hash
                    println!("--- Explorando Bloque con HASH {} ---", hash);
                    println!("NOTA: La búsqueda de bloques por altura no está implementada en el demonio aún. Debes proporcionar el hash completo.");
                    let response = client.post(node_url)
                        // CAMBIO: Añadido "id": 1
                        .json(&json!({"jsonrpc": "2.0", "method": "get_block_by_hash", "params": [{"hash": hash}], "id": 1}))
                        .send()?;
                    
                    let rpc_response: serde_json::Value = response.json()?;
                    if let Some(error) = rpc_response.get("error") {
                        return Err(format!("Error del nodo: {}", error).into());
                    }
                    let block: Block = serde_json::from_value(rpc_response["result"].clone())?;
                    println!("{:#?}", block);
                },
                ExploreCommands::Tx { id } => {
                    println!("--- Consultando ESTADO de Transacción {} ---", id); // CAMBIO: Mostrar ESTADO
                    println!("NOTA: La obtención completa de la transacción por ID no está implementada en el demonio, solo el estado.");
                     let response = client.post(node_url)
                        // CAMBIO: Llamar a get_transaction_status, no get_transaction_by_id
                        .json(&json!({"jsonrpc": "2.0", "method": "get_transaction_status", "params": [{"txid": id}], "id": 1}))
                        .send()?;
                    let rpc_response: serde_json::Value = response.json()?;
                    if let Some(error) = rpc_response.get("error") {
                        return Err(format!("Error del nodo al consultar estado de Tx: {}", error).into());
                    }
                    // Deserializar el enum TransactionStatus
                    let status: TransactionStatus = serde_json::from_value(rpc_response["result"].clone())?;
                    match status {
                        TransactionStatus::Pending => println!("Estado: Pendiente (en el mempool)."),
                        TransactionStatus::Confirmed { block_hash, block_height, confirmations } => {
                            println!("Estado: Confirmada.");
                            println!("  Bloque: {} (altura {})", &block_hash[..8], block_height);
                            println!("  Confirmaciones: {}", confirmations);
                        },
                        TransactionStatus::NotFound => println!("Estado: No encontrada (podría no haber sido propagada o fue rechazada)."),
                    }
                },
            }
        }
    }

    Ok(())
}