use actix::prelude::*;
use actix_web::{get, web, App, Error, HttpRequest, HttpResponse, HttpServer, Responder};
use actix_web_actors::ws;
use tera::{Context, Tera};
use actix_files::Files;

mod rpc;
mod ws_server;
mod ws_session;

use ws_server::Broadcaster;
use ws_session::WsSession;

// ELIMINADAS: use zarza_consensus::block::Block;
// ELIMINADAS: use zarza_consensus::transaction::Transaction;
// ELIMINADAS: use zarza_consensus::blockchain::AddressInfo;

// Importar BlockDisplayInfo desde rpc.rs
use rpc::BlockDisplayInfo; // Necesario para la página principal y block_page
use rpc::TransactionDisplayInfo; // Necesario para la página de transacción
use rpc::AddressInfo; // Necesario para la página de dirección

// Estado de la aplicación web
struct AppState {
    tera: Tera,
    rpc_client: reqwest::Client,
    node_url: String,
    broadcaster: Addr<Broadcaster>,
}

#[get("/")]
async fn index(data: web::Data<AppState>) -> impl Responder {
    let mut ctx = Context::new();

    match rpc::get_blockchain_info(&data).await {
        Ok(info) => {
            ctx.insert("info", &info);
            // CAMBIO: rpc::get_latest_blocks devuelve Vec<BlockDisplayInfo>
            match rpc::get_latest_blocks(&data, 10).await {
                Ok(blocks_display_info) => ctx.insert("blocks", &blocks_display_info), 
                Err(e) => {
                    log::error!("Error al obtener últimos bloques para index: {}", e);
                    ctx.insert("blocks", &Vec::<BlockDisplayInfo>::new()); 
                }
            };
        }
        Err(e) => {
            log::error!("Error al obtener información de la blockchain para index: {}", e);
            ctx.insert("blocks", &Vec::<BlockDisplayInfo>::new()); 
        }
    }
    
    let rendered = data.tera.render("index.html", &ctx).unwrap_or_else(|e| {
        log::error!("Error CRÍTICO al renderizar index.html: {}", e);
        format!("<h1>Error al renderizar la plantilla: {}</h1><p>Asegúrate de que las variables en `index.html` coinciden con las enviadas desde `main.rs`.</p>", e)
    });
    HttpResponse::Ok().content_type("text/html").body(rendered)
}

#[get("/block/{hash}")] 
async fn block_page(path: web::Path<String>, data: web::Data<AppState>) -> impl Responder {
    let mut ctx = Context::new();
    let hash = path.into_inner();
    ctx.insert("hash", &hash); 

    // CAMBIO: rpc::get_block devuelve BlockDisplayInfo
    if let Ok(block_display_info) = rpc::get_block(&data, &hash).await { 
        ctx.insert("block", &block_display_info); 
    } else {
        log::error!("No se pudo obtener el bloque con hash: {}", hash);
    }
    let rendered = data.tera.render("block.html", &ctx).unwrap_or_else(|e| {
        log::error!("Error CRÍTICO al renderizar block.html para hash {}: {}", hash, e);
        e.to_string()
    });
    HttpResponse::Ok().content_type("text/html").body(rendered)
}

#[get("/tx/{txid}")] 
async fn transaction_page(path: web::Path<String>, data: web::Data<AppState>) -> impl Responder {
    let txid = path.into_inner();
    let mut ctx = Context::new();
    ctx.insert("txid", &txid);

    // CAMBIO: rpc::get_transaction devuelve TransactionDisplayInfo
    if let Ok(transaction_display_info) = rpc::get_transaction(&data, &txid).await { 
        ctx.insert("transaction", &transaction_display_info); 
    } else {
        log::error!("No se pudo obtener la transacción completa: {}", txid);
    }
    let rendered = data.tera.render("transaction.html", &ctx).unwrap_or_else(|e| {
        log::error!("Error CRÍTICO al renderizar transaction.html para txid {}: {}", txid, e);
        e.to_string()
    });
    HttpResponse::Ok().content_type("text/html").body(rendered)
}

#[get("/address/{addr}")]
async fn address_page(path: web::Path<String>, data: web::Data<AppState>) -> impl Responder {
    let addr = path.into_inner();
    let mut ctx = Context::new();
    ctx.insert("address", &addr);
    
    // CAMBIO: rpc::get_address_info devuelve AddressInfo
    if let Ok(address_info) = rpc::get_address_info(&data, &addr).await { 
        ctx.insert("info", &address_info); 
    } else {
        log::error!("No se pudo obtener información de la dirección: {}", addr);
    }
    let rendered = data.tera.render("address.html", &ctx).unwrap_or_else(|e| {
        log::error!("Error CRÍTICO al renderizar address.html para dirección {}: {}", addr, e);
        e.to_string()
    });
    HttpResponse::Ok().content_type("text/html").body(rendered)
}

#[get("/ws")]
async fn websocket_route(req: HttpRequest, stream: web::Payload, data: web::Data<AppState>) -> Result<HttpResponse, Error> {
    ws::start(WsSession::new(data.broadcaster.clone()), &req, stream)
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    env_logger::init_from_env(env_logger::Env::new().default_filter_or("info"));
    
    let tera = match Tera::new("zarza-explorer/templates/**/*.html") {
        Ok(t) => t,
        Err(e) => {
            log::error!("Error al parsear las plantillas: {}", e);
            log::error!("Asegúrate de que la carpeta 'templates' existe dentro de 'zarza-explorer'");
            log::error!("Y que estás ejecutando este comando desde la raíz del proyecto (Zarza-main).");
            std::process::exit(1);
        }
    };
    log::info!("Plantillas HTML cargadas con éxito.");
    
    let broadcaster = Broadcaster::new().start();

    let app_state = web::Data::new(AppState {
        tera,
        rpc_client: reqwest::Client::new(),
        node_url: "http://127.0.0.1:18445/rpc".to_string(),
        broadcaster: broadcaster.clone(),
    });

    tokio::spawn(rpc::poll_new_blocks(app_state.clone()));

    log::info!("Iniciando Zarza Explorer en http://127.0.0.1:8080");

    HttpServer::new(move || {
        App::new()
            .app_data(app_state.clone())
            .service(index)
            .service(block_page)
            .service(transaction_page) 
            .service(address_page)
            .service(websocket_route)
            .service(Files::new("/static", "./zarza-explorer/static"))
    })
    .bind(("127.0.0.1", 8080))?
    .run()
    .await
}