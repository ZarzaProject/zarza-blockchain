//! # Servidor de Notificaciones WebSocket
//!
//! Este módulo define el actor `Broadcaster`, que actúa como un hub central
//! para gestionar todas las conexiones de WebSocket activas y distribuir
//! mensajes a todos los clientes conectados.

use actix::prelude::*;
use std::collections::HashMap;
use rand::{self, Rng, thread_rng};

/// Mensaje que una `WsSession` envía para conectarse al `Broadcaster`.
#[derive(Message)]
#[rtype(usize)]
pub struct Connect {
    pub addr: Recipient<NewBlockMessage>,
}

/// Mensaje que una `WsSession` envía para desconectarse.
#[derive(Message)]
#[rtype(result = "()")]
pub struct Disconnect {
    pub id: usize,
}

/// Mensaje que el `Broadcaster` envía a todas las `WsSession` cuando hay un nuevo bloque.
#[derive(Message, Clone)]
#[rtype(result = "()")]
pub struct NewBlockMessage {
    pub block_data_json: String, // CAMBIO: De html_content a block_data_json (String)
}

/// El actor `Broadcaster`. Mantiene un mapa de sesiones de clientes.
#[derive(Debug)]
pub struct Broadcaster {
    sessions: HashMap<usize, Recipient<NewBlockMessage>>,
}

impl Broadcaster {
    pub fn new() -> Broadcaster {
        Broadcaster {
            sessions: HashMap::new(),
        }
    }

    fn send_message(&self, _message: &str) { // CAMBIO: Renombrado a _message
        log::warn!("Broadcaster::send_message llamado con string. Debería usarse NewBlockMessage::block_data_json.");
    }
}

impl Actor for Broadcaster {
    type Context = Context<Self>;
}

/// Handler para los mensajes de conexión.
impl Handler<Connect> for Broadcaster {
    type Result = usize;

    fn handle(&mut self, msg: Connect, _: &mut Context<Self>) -> Self::Result {
        log::info!("Nueva sesión de WebSocket conectándose...");

        let id = thread_rng().gen::<usize>();
        self.sessions.insert(id, msg.addr);
        
        log::info!("Sesión {} conectada. Total de sesiones: {}", id, self.sessions.len());
        id
    }
}

/// Handler para los mensajes de desconexión.
impl Handler<Disconnect> for Broadcaster {
    type Result = ();

    fn handle(&mut self, msg: Disconnect, _: &mut Context<Self>) {
        if self.sessions.remove(&msg.id).is_some() {
            log::info!("Sesión {} desconectada. Total de sesiones: {}", msg.id, self.sessions.len());
        }
    }
}

/// Handler para los mensajes de nuevo bloque que vienen del poller de RPC.
impl Handler<NewBlockMessage> for Broadcaster {
    type Result = ();
    
    fn handle(&mut self, msg: NewBlockMessage, _: &mut Context<Self>) {
        log::info!("Transmitiendo nuevo bloque (JSON) a {} clientes.", self.sessions.len());
        for addr in self.sessions.values() {
            addr.do_send(msg.clone());
        }
    }
}