use askama::Template;
use serde::{Deserialize, Serialize};
use zarza_core::{Block, Transaction};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockchainStats {
    pub height: u64,
    pub difficulty: u64,
    pub total_supply: u64,
    pub mempool_transactions: usize,
    pub mempool_size: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockInfo {
    pub hash: String,
    pub height: u64,
    pub timestamp: u64,
    pub previous_hash: String,
    pub merkle_root: String,
    pub nonce: u64,
    pub difficulty: u64,
    pub transaction_count: usize,
    pub size: usize,
    pub formatted_timestamp: String,
    pub formatted_size: String,
}

impl BlockInfo {
    pub fn from_block(block: Block) -> Self {
        let size = serde_json::to_string(&block).unwrap_or_default().len();
        let formatted_timestamp = format_timestamp(block.header.timestamp);
        let formatted_size = format_bytes(size);

        Self {
            hash: block.header.hash,
            height: block.header.height,
            timestamp: block.header.timestamp,
            previous_hash: block.header.previous_hash,
            merkle_root: block.header.merkle_root,
            nonce: block.header.nonce,
            difficulty: block.header.difficulty,
            transaction_count: block.transactions.len(),
            size,
            formatted_timestamp,
            formatted_size,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionInfo {
    pub id: String,
    pub input_count: usize,
    pub output_count: usize,
    pub fee: u64,
    pub timestamp: u64,
    pub size: usize,
    pub formatted_timestamp: String,
    pub formatted_fee: String,
    pub formatted_size: String,
    pub inputs: Vec<TransactionInputInfo>,
    pub outputs: Vec<TransactionOutputInfo>,
}

impl TransactionInfo {
    pub fn from_transaction(transaction: Transaction) -> Self {
        let size = serde_json::to_string(&transaction).unwrap_or_default().len();
        let formatted_timestamp = format_timestamp(transaction.timestamp);
        let formatted_fee = format_zarza(transaction.fee);
        let formatted_size = format_bytes(size);

        let inputs: Vec<TransactionInputInfo> = transaction.inputs
            .into_iter()
            .map(TransactionInputInfo::from_input)
            .collect();

        let outputs: Vec<TransactionOutputInfo> = transaction.outputs
            .into_iter()
            .enumerate()
            .map(|(index, output)| TransactionOutputInfo::from_output(output, index as u32))
            .collect();

        Self {
            id: transaction.id,
            input_count: inputs.len(),
            output_count: outputs.len(),
            fee: transaction.fee,
            timestamp: transaction.timestamp,
            size,
            formatted_timestamp,
            formatted_fee,
            formatted_size,
            inputs,
            outputs,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionInputInfo {
    pub previous_tx_id: String,
    pub output_index: u32,
    pub script_sig: String,
    pub sequence: String,
    pub short_tx_id: String,
}

impl TransactionInputInfo {
    pub fn from_input(input: zarza_core::TransactionInput) -> Self {
        let short_tx_id = if input.previous_tx_id.len() > 16 {
            format!("{}...{}", &input.previous_tx_id[..8], &input.previous_tx_id[input.previous_tx_id.len()-8..])
        } else {
            input.previous_tx_id.clone()
        };

        Self {
            previous_tx_id: input.previous_tx_id,
            output_index: input.output_index,
            script_sig: input.script_sig,
            sequence: input.sequence,
            short_tx_id,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionOutputInfo {
    pub index: u32,
    pub amount: u64,
    pub recipient_address: String,
    pub script_pub_key: String,
    pub formatted_amount: String,
    pub short_address: String,
}

impl TransactionOutputInfo {
    pub fn from_output(output: zarza_core::TransactionOutput, index: u32) -> Self {
        let formatted_amount = format_zarza(output.amount);
        let short_address = if output.recipient_address.len() > 16 {
            format!("{}...{}", &output.recipient_address[..8], &output.recipient_address[output.recipient_address.len()-8..])
        } else {
            output.recipient_address.clone()
        };

        Self {
            index,
            amount: output.amount,
            recipient_address: output.recipient_address,
            script_pub_key: output.script_pub_key,
            formatted_amount,
            short_address,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddressInfo {
    pub address: String,
    pub balance: u64,
    pub transaction_count: usize,
    pub transactions: Vec<TransactionInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub result_type: String,
    pub identifier: String,
    pub description: String,
    pub url: String,
}

// Template structs
#[derive(Template)]
#[template(path = "home.html")]
pub struct HomeTemplate {
    pub stats: BlockchainStats,
    pub recent_blocks: Vec<BlockInfo>,
    pub recent_transactions: Vec<TransactionInfo>,
}

#[derive(Template)]
#[template(path = "block.html")]
pub struct BlockTemplate {
    pub block: BlockInfo,
}

#[derive(Template)]
#[template(path = "transaction.html")]
pub struct TransactionTemplate {
    pub transaction: TransactionInfo,
}

#[derive(Template)]
#[template(path = "address.html")]
pub struct AddressTemplate {
    pub address: AddressInfo,
}

#[derive(Template)]
#[template(path = "blocks.html")]
pub struct BlocksTemplate {
    pub blocks: Vec<BlockInfo>,
    pub current_page: usize,
    pub total_pages: usize,
    pub has_prev: bool,
    pub has_next: bool,
    pub prev_page: usize,
    pub next_page: usize,
}

#[derive(Template)]
#[template(path = "mempool.html")]
pub struct MempoolTemplate {
    pub transaction_count: usize,
    pub total_size: usize,
    pub total_fees: u64,
    pub transactions: Vec<TransactionInfo>,
}

#[derive(Template)]
#[template(path = "search.html")]
pub struct SearchTemplate {
    pub query: String,
    pub results: Vec<SearchResult>,
    pub no_results: bool,
}

#[derive(Template)]
#[template(path = "not_found.html")]
pub struct NotFoundTemplate {
    pub item_type: String,
    pub identifier: String,
}

// Utility functions
pub fn format_timestamp(timestamp: u64) -> String {
    let datetime = chrono::DateTime::from_timestamp(timestamp as i64, 0)
        .unwrap_or_else(|| chrono::Utc::now());
    datetime.format("%Y-%m-%d %H:%M:%S UTC").to_string()
}

pub fn format_zarza(amount: u64) -> String {
    let zarza = amount as f64 / 100_000_000.0;
    format!("{:.8} ZARZA", zarza)
}

pub fn format_bytes(bytes: usize) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB"];
    let mut size = bytes as f64;
    let mut unit_index = 0;

    while size >= 1024.0 && unit_index < UNITS.len() - 1 {
        size /= 1024.0;
        unit_index += 1;
    }

    format!("{:.2} {}", size, UNITS[unit_index])
}

pub fn format_hash(hash: &str, length: usize) -> String {
    if hash.len() <= length {
        hash.to_string()
    } else {
        let half = length / 2;
        format!("{}...{}", &hash[..half], &hash[hash.len()-half..])
    }
}

pub fn format_difficulty(difficulty: u64) -> String {
    if difficulty >= 1_000_000_000 {
        format!("{:.2}G", difficulty as f64 / 1_000_000_000.0)
    } else if difficulty >= 1_000_000 {
        format!("{:.2}M", difficulty as f64 / 1_000_000.0)
    } else if difficulty >= 1_000 {
        format!("{:.2}K", difficulty as f64 / 1_000.0)
    } else {
        difficulty.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_zarza() {
        assert_eq!(format_zarza(100_000_000), "1.00000000 ZARZA");
        assert_eq!(format_zarza(50_000_000), "0.50000000 ZARZA");
        assert_eq!(format_zarza(1), "0.00000001 ZARZA");
    }

    #[test]
    fn test_format_bytes() {
        assert_eq!(format_bytes(1024), "1.00 KB");
        assert_eq!(format_bytes(1048576), "1.00 MB");
        assert_eq!(format_bytes(500), "500.00 B");
    }

    #[test]
    fn test_format_hash() {
        let hash = "abcdefghijklmnopqrstuvwxyz1234567890";
        assert_eq!(format_hash(hash, 16), "abcdefgh...67890");
        assert_eq!(format_hash("short", 16), "short");
    }

    #[test]
    fn test_format_difficulty() {
        assert_eq!(format_difficulty(1_500_000_000), "1.50G");
        assert_eq!(format_difficulty(2_500_000), "2.50M");
        assert_eq!(format_difficulty(1_500), "1.50K");
        assert_eq!(format_difficulty(500), "500");
    }

    #[test]
    fn test_format_timestamp() {
        let timestamp = 1640995200; // 2022-01-01 00:00:00 UTC
        let formatted = format_timestamp(timestamp);
        assert!(formatted.contains("2022-01-01"));
    }
}