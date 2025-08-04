use serde::{Deserialize, Serialize};
use zarza_core::{Block, Transaction, TransactionInput, TransactionOutput};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorResponse {
    pub error: String,
    pub message: String,
    pub timestamp: i64,
}

impl ErrorResponse {
    pub fn new(error: &str, message: &str) -> Self {
        Self {
            error: error.to_string(),
            message: message.to_string(),
            timestamp: chrono::Utc::now().timestamp(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockResponse {
    pub hash: String,
    pub height: u64,
    pub timestamp: u64,
    pub previous_hash: String,
    pub merkle_root: String,
    pub nonce: u64,
    pub difficulty: u64,
    pub transaction_count: usize,
    pub transactions: Vec<String>, // Transaction IDs
    pub size: usize,
}

impl BlockResponse {
    pub fn from_block(block: Block) -> Self {
        let transactions: Vec<String> = block.transactions.iter().map(|tx| tx.id.clone()).collect();
        let size = serde_json::to_string(&block).unwrap_or_default().len();

        Self {
            hash: block.header.hash,
            height: block.header.height,
            timestamp: block.header.timestamp,
            previous_hash: block.header.previous_hash,
            merkle_root: block.header.merkle_root,
            nonce: block.header.nonce,
            difficulty: block.header.difficulty,
            transaction_count: block.transactions.len(),
            transactions,
            size,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockchainInfoResponse {
    pub height: u64,
    pub best_block_hash: Option<String>,
    pub difficulty: u64,
    pub total_supply: u64,
    pub chain_work: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionResponse {
    pub id: String,
    pub inputs: Vec<TransactionInputResponse>,
    pub outputs: Vec<TransactionOutputResponse>,
    pub fee: u64,
    pub timestamp: u64,
    pub block_hash: Option<String>,
    pub block_height: Option<u64>,
    pub confirmations: u64,
    pub size: usize,
}

impl TransactionResponse {
    pub fn from_transaction(transaction: Transaction) -> Self {
        let inputs: Vec<TransactionInputResponse> = transaction.inputs
            .into_iter()
            .map(TransactionInputResponse::from_input)
            .collect();

        let outputs: Vec<TransactionOutputResponse> = transaction.outputs
            .into_iter()
            .map(TransactionOutputResponse::from_output)
            .collect();

        let size = serde_json::to_string(&transaction).unwrap_or_default().len();

        Self {
            id: transaction.id,
            inputs,
            outputs,
            fee: transaction.fee,
            timestamp: transaction.timestamp,
            block_hash: None, // Would be filled from blockchain data
            block_height: None, // Would be filled from blockchain data
            confirmations: 0, // Would be calculated
            size,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionInputResponse {
    pub previous_tx_id: String,
    pub output_index: u32,
    pub script_sig: String,
    pub sequence: String,
    pub value: Option<u64>, // From referenced output
    pub address: Option<String>, // From referenced output
}

impl TransactionInputResponse {
    pub fn from_input(input: TransactionInput) -> Self {
        Self {
            previous_tx_id: input.previous_tx_id,
            output_index: input.output_index,
            script_sig: input.script_sig,
            sequence: input.sequence,
            value: None, // Would need to look up from UTXO set
            address: None, // Would need to look up from UTXO set
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionOutputResponse {
    pub index: u32,
    pub value: u64,
    pub address: String,
    pub script_pub_key: String,
    pub spent: bool,
}

impl TransactionOutputResponse {
    pub fn from_output(output: TransactionOutput) -> Self {
        Self {
            index: 0, // Would be set based on position in transaction
            value: output.amount,
            address: output.recipient_address,
            script_pub_key: output.script_pub_key,
            spent: false, // Would be determined from UTXO set
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendTransactionRequest {
    pub raw_transaction: String, // Hex-encoded transaction
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MempoolInfoResponse {
    pub transaction_count: usize,
    pub total_size: usize,
    pub total_fees: u64,
    pub max_size: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BalanceResponse {
    pub address: String,
    pub balance: u64,
    pub confirmed_balance: u64,
    pub unconfirmed_balance: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MiningInfoResponse {
    pub is_mining: bool,
    pub hash_rate: f64,
    pub blocks_mined: u64,
    pub current_difficulty: u64,
    pub threads: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerInfo {
    pub id: String,
    pub address: String,
    pub version: String,
    pub connected_since: u64,
    pub last_seen: u64,
    pub bytes_sent: u64,
    pub bytes_received: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerInfoResponse {
    pub peer_count: usize,
    pub peers: Vec<PeerInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkInfoResponse {
    pub version: String,
    pub protocol_version: u32,
    pub connections: usize,
    pub network_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateWalletRequest {
    pub name: String,
    pub passphrase: Option<String>,
    pub mnemonic: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WalletInfoResponse {
    pub name: String,
    pub balance: u64,
    pub address_count: usize,
    pub transaction_count: usize,
    pub encrypted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddressInfoResponse {
    pub address: String,
    pub balance: u64,
    pub transaction_count: usize,
    pub label: Option<String>,
    pub is_change: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendCoinsRequest {
    pub to_address: String,
    pub amount: u64,
    pub fee_rate: Option<u64>,
    pub subtract_fee_from_amount: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendCoinsResponse {
    pub transaction_id: String,
    pub fee: u64,
    pub size: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EstimateFeeRequest {
    pub target_blocks: u32,
    pub estimate_mode: Option<String>, // "ECONOMICAL" or "CONSERVATIVE"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EstimateFeeResponse {
    pub fee_rate: u64, // satoshis per byte
    pub blocks: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidateAddressResponse {
    pub is_valid: bool,
    pub address: Option<String>,
    pub script_pub_key: Option<String>,
    pub is_mine: Option<bool>,
    pub is_watchonly: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetNewAddressRequest {
    pub label: Option<String>,
    pub address_type: Option<String>, // "legacy", "p2sh-segwit", "bech32"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListTransactionsRequest {
    pub account: Option<String>,
    pub count: Option<u32>,
    pub skip: Option<u32>,
    pub include_watchonly: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionListItem {
    pub transaction_id: String,
    pub category: String, // "send", "receive", "generate"
    pub amount: i64, // Negative for sends, positive for receives
    pub fee: Option<u64>,
    pub confirmations: u64,
    pub block_hash: Option<String>,
    pub block_index: Option<u32>,
    pub block_time: Option<u64>,
    pub time: u64,
    pub time_received: u64,
    pub address: Option<String>,
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupWalletRequest {
    pub destination: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportPrivateKeyRequest {
    pub private_key: String,
    pub label: Option<String>,
    pub rescan: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DumpPrivateKeyResponse {
    pub private_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignMessageRequest {
    pub address: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignMessageResponse {
    pub signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyMessageRequest {
    pub address: String,
    pub signature: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyMessageResponse {
    pub valid: bool,
}

// Batch request support
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchRequest {
    pub requests: Vec<RpcRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcRequest {
    pub id: Option<serde_json::Value>,
    pub method: String,
    pub params: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcResponse {
    pub id: Option<serde_json::Value>,
    pub result: Option<serde_json::Value>,
    pub error: Option<RpcError>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
    pub data: Option<serde_json::Value>,
}

impl RpcError {
    pub fn new(code: i32, message: &str) -> Self {
        Self {
            code,
            message: message.to_string(),
            data: None,
        }
    }

    pub fn with_data(code: i32, message: &str, data: serde_json::Value) -> Self {
        Self {
            code,
            message: message.to_string(),
            data: Some(data),
        }
    }
}

// Standard RPC error codes
pub mod error_codes {
    pub const PARSE_ERROR: i32 = -32700;
    pub const INVALID_REQUEST: i32 = -32600;
    pub const METHOD_NOT_FOUND: i32 = -32601;
    pub const INVALID_PARAMS: i32 = -32602;
    pub const INTERNAL_ERROR: i32 = -32603;
    
    // Application specific errors
    pub const WALLET_ERROR: i32 = -4;
    pub const WALLET_INSUFFICIENT_FUNDS: i32 = -6;
    pub const WALLET_INVALID_ADDRESS_OR_KEY: i32 = -5;
    pub const WALLET_KEYPOOL_RAN_OUT: i32 = -12;
    pub const WALLET_UNLOCK_NEEDED: i32 = -13;
    pub const WALLET_PASSPHRASE_INCORRECT: i32 = -14;
    pub const WALLET_WRONG_ENC_STATE: i32 = -15;
    pub const WALLET_ENCRYPTION_FAILED: i32 = -16;
    pub const WALLET_ALREADY_UNLOCKED: i32 = -17;
    pub const WALLET_NOT_FOUND: i32 = -18;
    pub const WALLET_NOT_SPECIFIED: i32 = -19;
}

#[cfg(test)]
mod tests {
    use super::*;
    use zarza_core::{BlockHeader, Transaction};

    #[test]
    fn test_error_response_creation() {
        let error = ErrorResponse::new("TEST_ERROR", "This is a test error");
        assert_eq!(error.error, "TEST_ERROR");
        assert_eq!(error.message, "This is a test error");
        assert!(error.timestamp > 0);
    }

    #[test]
    fn test_block_response_from_block() {
        let header = BlockHeader {
            hash: "test_hash".to_string(),
            height: 100,
            timestamp: 1234567890,
            previous_hash: "prev_hash".to_string(),
            merkle_root: "merkle_root".to_string(),
            nonce: 12345,
            difficulty: 1000,
        };

        let block = Block {
            header,
            transactions: vec![],
        };

        let response = BlockResponse::from_block(block);
        assert_eq!(response.hash, "test_hash");
        assert_eq!(response.height, 100);
        assert_eq!(response.transaction_count, 0);
    }

    #[test]
    fn test_rpc_error_creation() {
        let error = RpcError::new(-1, "Test error");
        assert_eq!(error.code, -1);
        assert_eq!(error.message, "Test error");
        assert!(error.data.is_none());

        let error_with_data = RpcError::with_data(-2, "Test error with data", serde_json::json!({"key": "value"}));
        assert_eq!(error_with_data.code, -2);
        assert!(error_with_data.data.is_some());
    }
}