//! # Zarza Miner v2.2 - Edición con PoW Correcto
// ... (comentarios iguales)

use std::error::Error;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use clap::Parser;
use log::{info, warn, error, debug};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use zarza_consensus::block::{Block, BlockHeader};
use zarza_consensus::transaction::Transaction;
use zrzhash::ZRZHasher;

mod cli;

// ... (structs `MiningWork`, `WorkState`, `MinerController`, `Stats` iguales) ...
#[derive(Serialize, Deserialize, Debug, Clone)]
struct MiningWork {
    height: u64,
    previous_hash: String,
    merkle_root: String,
    target: [u8; 32],
    transactions: Vec<Transaction>,
}
struct WorkState {
    current_work: Option<MiningWork>,
    height: u64,
}
struct MinerController {
    node_url: String,
    mining_address: String,
    threads: usize,
    client: Client,
    work_state: Arc<Mutex<WorkState>>,
    stats: Arc<Stats>,
    shutdown: Arc<AtomicBool>,
}
#[derive(Default)]
struct Stats {
    hashes_since_report: AtomicU64,
    solutions_found: AtomicU64,
    shares_accepted: AtomicU64,
    shares_rejected: AtomicU64,
}


struct Solver {
    id: usize,
    work_state: Arc<Mutex<WorkState>>,
    stats: Arc<Stats>,
    solution_tx: crossbeam_channel::Sender<Block>,
}

// ... (`MinerController` impl igual) ...
impl MinerController {
    fn new(args: cli::CliArgs) -> Self {
        let work_state = Arc::new(Mutex::new(WorkState {
            current_work: None,
            height: 0,
        }));
        Self {
            node_url: args.node,
            mining_address: args.address,
            threads: args.threads,
            client: Client::builder().timeout(Duration::from_secs(10)).build().unwrap(),
            work_state,
            stats: Arc::new(Stats::default()),
            shutdown: Arc::new(AtomicBool::new(false)),
        }
    }

    fn run(&self) {
        info!("🚀 Iniciando Miner Controller para la dirección: {}", self.mining_address);
        self.setup_shutdown_handler();

        let (solution_tx, solution_rx) = crossbeam_channel::unbounded::<Block>();
        
        for i in 0..self.threads {
            let solver = Solver {
                id: i,
                work_state: self.work_state.clone(),
                stats: self.stats.clone(),
                solution_tx: solution_tx.clone(),
            };
            thread::spawn(move || solver.run());
        }
        info!("✅ {} hilos de minería (solvers) iniciados y listos.", self.threads);
        
        let stats_thread = StatsThread::new(self.stats.clone(), self.work_state.clone(), self.shutdown.clone());
        thread::spawn(move || stats_thread.run());

        loop {
            if self.shutdown.load(Ordering::Relaxed) { break; }

            if let Err(e) = self.update_work() {
                error!("Error al obtener trabajo del demonio: {}. Reintentando...", e);
                thread::sleep(Duration::from_secs(5));
                continue;
            }

            if let Ok(solution) = solution_rx.recv_timeout(Duration::from_secs(1)) {
                info!("✨ Solución recibida del solver. Altura: {}, Nonce: {}. Enviando al nodo...", solution.header.index, solution.header.nonce);
                self.stats.solutions_found.fetch_add(1, Ordering::Relaxed);
                
                if self.submit_solution(&solution) {
                    self.stats.shares_accepted.fetch_add(1, Ordering::Relaxed);
                    info!("✅ ¡Bloque ACEPTADO por la red!");
                    let _ = self.update_work();
                } else {
                    self.stats.shares_rejected.fetch_add(1, Ordering::Relaxed);
                    warn!("❌ Bloque RECHAZADO por la red.");
                }
            }
        }
        
        info!("Miner Controller apagado.");
    }

    fn update_work(&self) -> Result<(), Box<dyn Error>> {
        let response = self.client.post(&format!("{}/rpc", self.node_url))
            .json(&json!({
                "jsonrpc": "2.0",
                "method": "get_block_template",
                "params": [{"mining_address": self.mining_address}],
                "id": "getwork"
            }))
            .send()?;
            
        let rpc_response: serde_json::Value = response.json()?;
        if let Some(error) = rpc_response.get("error") {
            return Err(format!("Error RPC del nodo: {}", error).into());
        }

        let new_work: MiningWork = serde_json::from_value(rpc_response["result"].clone())?;
        
        let mut work_state = self.work_state.lock().unwrap();
        if work_state.height < new_work.height {
            info!("🔄 Nuevo trabajo recibido para el bloque #{}", new_work.height);
            work_state.current_work = Some(new_work.clone());
            work_state.height = new_work.height;
        }
        Ok(())
    }
    
    fn submit_solution(&self, block: &Block) -> bool {
        match self.client.post(&format!("{}/rpc", self.node_url))
            .json(&json!({
                "jsonrpc": "2.0",
                "method": "submit_block",
                "params": [block],
                "id": "submit"
            }))
            .send() {
                Ok(response) => {
                    let text = response.text().unwrap_or_default();
                    debug!("Respuesta del nodo a submit_block: {}", text);
                    text.contains("accepted")
                }
                Err(e) => {
                    error!("Fallo al enviar la solución al nodo: {}", e);
                    false
                }
            }
    }

    fn setup_shutdown_handler(&self) {
        let shutdown = self.shutdown.clone();
        ctrlc::set_handler(move || {
            warn!("🚨 Señal de apagado (Ctrl-C) recibida. Terminando todos los hilos...");
            shutdown.store(true, Ordering::Relaxed);
        }).expect("Error al establecer el manejador de Ctrl-C");
    }
}


impl Solver {
    fn run(&self) {
        info!("[Solver #{}] Iniciado y esperando trabajo.", self.id);
        let hasher = ZRZHasher::new();
        let mut nonce = rand::random::<u64>();

        loop {
            let work = match self.work_state.lock().unwrap().current_work.clone() {
                Some(w) => w,
                None => {
                    thread::sleep(Duration::from_millis(100));
                    continue;
                }
            };
            
            let work_height = work.height;
            
            let mut header = BlockHeader {
                index: work.height,
                timestamp: chrono::Utc::now().timestamp(),
                previous_hash: work.previous_hash,
                merkle_root: work.merkle_root,
                target: work.target,
                hash: String::new(),
                nonce: 0,
            };
            
            let mut hashes_done: u64 = 0;

            while self.work_state.lock().unwrap().height == work_height {
                // --- INICIO DE LA CORRECCIÓN CRÍTICA ---
                // 1. Actualizamos el timestamp y el nonce en la cabecera EN CADA ITERACIÓN.
                header.timestamp = chrono::Utc::now().timestamp();
                header.nonce = nonce;
                
                // 2. Serializamos la cabecera COMPLETA para hashear.
                let data_to_hash = header.to_bytes();
                
                // 3. Verificamos la prueba de trabajo con los datos correctos.
                if hasher.verify(&data_to_hash, nonce, &header.target) {
                    // Si es válido, el hash final se calcula sobre estos mismos datos.
                    header.hash = hex::encode(hasher.hash(&data_to_hash, nonce));
                    
                    let solution_block = Block {
                        header: header.clone(),
                        transactions: work.transactions.clone(),
                    };
                    self.solution_tx.send(solution_block).unwrap();
                }
                // --- FIN DE LA CORRECCIÓN CRÍTICA ---
                
                nonce = nonce.wrapping_add(1);
                hashes_done += 1;
                
                if hashes_done % 1024 == 0 {
                    self.stats.hashes_since_report.fetch_add(1024, Ordering::Relaxed);
                }
            }
            
            self.stats.hashes_since_report.fetch_add(hashes_done % 1024, Ordering::Relaxed);
        }
    }
}


// ... (struct y `impl StatsThread` iguales) ...
struct StatsThread {
    stats: Arc<Stats>,
    work_state: Arc<Mutex<WorkState>>,
    shutdown: Arc<AtomicBool>,
}

impl StatsThread {
    fn new(stats: Arc<Stats>, work_state: Arc<Mutex<WorkState>>, shutdown: Arc<AtomicBool>) -> Self {
        Self { stats, work_state, shutdown }
    }
    
    fn run(&self) {
        let report_interval = Duration::from_secs(10);
        while !self.shutdown.load(Ordering::Relaxed) {
            thread::sleep(report_interval);
            
            let hash_count = self.stats.hashes_since_report.swap(0, Ordering::Relaxed);
            let hashrate = hash_count as f64 / report_interval.as_secs_f64();
            
            let height = self.work_state.lock().unwrap().height;

            info!(
                "📊 [Estadísticas] Hashrate: {:.2} kH/s | Altura: {} | Soluciones (A/R): {}/{} | Total Encontradas: {}",
                hashrate / 1000.0,
                height,
                self.stats.shares_accepted.load(Ordering::Relaxed),
                self.stats.shares_rejected.load(Ordering::Relaxed),
                self.stats.solutions_found.load(Ordering::Relaxed)
            );
        }
    }
}


fn main() -> Result<(), Box<dyn Error>> {
    pretty_env_logger::init();
    let args = cli::CliArgs::parse();
    
    let controller = MinerController::new(args);
    controller.run();
    
    Ok(())
}