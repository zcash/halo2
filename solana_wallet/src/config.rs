//! Wallet configuration for the Solana zk-wallet.

/// Configuration for the Solana zk-wallet.
#[derive(Debug, Clone)]
pub struct WalletConfig {
    /// The Solana RPC endpoint to use.
    pub rpc_url: String,
    /// The wallet address.
    pub wallet_address: String,
    /// Number of Merkle tree leaves.
    pub merkle_tree_size: usize,
    /// Maximum transfer amount.
    pub max_transfer: u64,
    /// Enable proof caching.
    pub enable_caching: bool,
}

impl Default for WalletConfig {
    fn default() -> Self {
        Self {
            rpc_url: "https://api.mainnet-beta.solana.com".to_string(),
            wallet_address: super::DEFAULT_WALLET_ADDRESS.to_string(),
            merkle_tree_size: 4096,
            max_transfer: 1_000_000,
            enable_caching: true,
        }
    }
}

impl WalletConfig {
    /// Create a new wallet config for a specific token.
    pub fn for_token(token_address: &str) -> Self {
        Self {
            rpc_url: "https://api.mainnet-beta.solana.com".to_string(),
            wallet_address: super::DEFAULT_WALLET_ADDRESS.to_string(),
            merkle_tree_size: 4096,
            max_transfer: 1_000_000,
            enable_caching: true,
        }
    }
}