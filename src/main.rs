use anyhow::Result;
use clap::{Parser, Subcommand};
use tracing::{info, Level};
use tracing_subscriber;

use zarza_core::config::Config;
use zarza_daemon::ZarzaDaemon;
use zarza_miner::ZarzaMiner;
use zarza_wallet::ZarzaWallet;
use zarza_explorer::ZarzaExplorer;

#[derive(Parser)]
#[command(name = "zarza")]
#[command(about = "Zarza Cryptocurrency Node")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Start the Zarza daemon
    Daemon {
        #[arg(short, long, default_value = "config/zarza.toml")]
        config: String,
    },
    /// Start mining
    Mine {
        #[arg(short, long)]
        address: String,
        #[arg(short, long, default_value = "1")]
        threads: usize,
    },
    /// Wallet operations
    Wallet {
        #[command(subcommand)]
        wallet_cmd: WalletCommands,
    },
    /// Start block explorer
    Explorer {
        #[arg(short, long, default_value = "8080")]
        port: u16,
    },
}

#[derive(Subcommand)]
enum WalletCommands {
    /// Create new wallet
    Create {
        #[arg(short, long)]
        name: String,
    },
    /// Get wallet balance
    Balance {
        #[arg(short, long)]
        address: String,
    },
    /// Send transaction
    Send {
        #[arg(short, long)]
        to: String,
        #[arg(short, long)]
        amount: u64,
        #[arg(short, long)]
        from: String,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    // Initialize tracing
    tracing_subscriber::fmt()
        .with_max_level(Level::INFO)
        .init();

    let cli = Cli::parse();

    match cli.command {
        Commands::Daemon { config } => {
            info!("Starting Zarza daemon with config: {}", config);
            let config = Config::load(&config)?;
            let daemon = ZarzaDaemon::new(config).await?;
            daemon.run().await?;
        }
        Commands::Mine { address, threads } => {
            info!("Starting mining to address: {} with {} threads", address, threads);
            let miner = ZarzaMiner::new(address, threads).await?;
            miner.start_mining().await?;
        }
        Commands::Wallet { wallet_cmd } => {
            match wallet_cmd {
                WalletCommands::Create { name } => {
                    let wallet = ZarzaWallet::create_new(&name)?;
                    println!("Created wallet: {}", wallet.get_address());
                }
                WalletCommands::Balance { address } => {
                    let wallet = ZarzaWallet::load(&address)?;
                    let balance = wallet.get_balance().await?;
                    println!("Balance: {} ZARZA", balance);
                }
                WalletCommands::Send { to, amount, from } => {
                    let wallet = ZarzaWallet::load(&from)?;
                    let tx_hash = wallet.send_transaction(&to, amount).await?;
                    println!("Transaction sent: {}", tx_hash);
                }
            }
        }
        Commands::Explorer { port } => {
            info!("Starting block explorer on port: {}", port);
            let explorer = ZarzaExplorer::new(port).await?;
            explorer.start().await?;
        }
    }

    Ok(())
}