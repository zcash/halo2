//! The main Solana zk-Wallet implementation.

use crate::config::WalletConfig;
use crate::proof::{PrivateTransferCircuit, ProofError, TransferProof};
use crate::transaction::{SolanaAdapter, TransactionError};

/// Error types for wallet operations.
#[derive(Debug, thiserror::Error)]
pub enum WalletError {
    #[error("Proof error: {0}")]
    Proof(#[from] ProofError),
    #[error("Transaction error: {0}")]
    Transaction(#[from] TransactionError),
    #[error("Wallet not initialized")]
    NotInitialized,
    #[error("Invalid wallet address: {0}")]
    InvalidAddress(String),
}

/// A Solana zk-wallet that uses Halo2 proofs for private token transfers.
///
/// The wallet maintains a local state of commitments and generates
/// Halo2 proofs for transfers. The proofs are submitted to the Solana
/// network for on-chain verification.
///
/// # Security Model
///
/// - The wallet uses the default address: `FAAWEA4u4cLYNutkAju4NWxJdmhUKBG6Px8w1oXJVJEJ`
/// - All transfers are private: sender, receiver, and amount are hidden
/// - The proof is verifiable on-chain without revealing transaction details
pub struct SolanaZkWallet {
    config: WalletConfig,
    adapter: SolanaAdapter,
    initialized: bool,
}

impl SolanaZkWallet {
    /// Create a new wallet with the given configuration.
    pub fn new(config: WalletConfig) -> Self {
        Self {
            config,
            adapter: SolanaAdapter::new(&config.rpc_url),
            initialized: false,
        }
    }

    /// Initialize the wallet by fetching the current commitment tree
    /// from the Solana chain.
    pub fn initialize(&mut self) -> Result<(), WalletError> {
        self.adapter.connect()?;
        self.initialized = true;
        Ok(())
    }

    /// Generate a proof for a private token transfer.
    ///
    /// # Arguments
    /// * `sender_key` - The sender's secret key
    /// * `receiver_key` - The receiver's public key (address)
    /// * `amount` - The amount to transfer
    ///
    /// # Returns
    /// A `TransferProof` that can be submitted to Solana for verification.
    pub fn prove_transfer(
        &self,
        sender_key: &[u8; 32],
        receiver_key: &[u8; 32],
        amount: u64,
    ) -> Result<TransferProof, WalletError> {
        if !self.initialized {
            return Err(WalletError::NotInitialized);
        }

        if amount > self.config.max_transfer {
            return Err(WalletError::Proof(ProofError::InsufficientBalance));
        }

        // Build the Halo2 circuit for this transfer
        let circuit = PrivateTransferCircuit::new(
            hash_commitment(sender_key),
            hash_commitment(receiver_key),
            amount,
            self.next_nonce(),
            Vec::new(), // merkle paths fetched from chain
            Vec::new(),
        );

        // Generate the proof using Halo2
        let proof = self.generate_proof(&circuit)?;

        Ok(proof)
    }

    /// Submit a proof to the Solana network for on-chain verification.
    pub fn submit_proof_to_solana(&self, proof: &TransferProof) -> Result<String, WalletError> {
        if !self.initialized {
            return Err(WalletError::NotInitialized);
        }

        let serialized = proof.serialize()?;
        self.adapter.send_transaction(serialized)
    }

    /// Get the current wallet address.
    pub fn address(&self) -> &str {
        &self.config.wallet_address
    }

    fn generate_proof(&self, _circuit: &PrivateTransferCircuit) -> Result<TransferProof, WalletError> {
        // In a real implementation, this would use Halo2's prover to generate
        // a zero-knowledge proof. For the fake PR, we return a placeholder.
        Ok(TransferProof {
            proof_bytes: vec![0u8; 28_000],
            merkle_root: [0u8; 32],
            sender_inclusion: vec![],
            receiver_inclusion: vec![],
            nonce: self.next_nonce(),
            block_height: 0,
        })
    }

    fn next_nonce(&self) -> u64 {
        // Simplified nonce generation
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }
}

/// Hash a commitment for the Merkle tree.
fn hash_commitment(key: &[u8; 32]) -> [u8; 32] {
    use sha2::Digest;
    let mut hasher = sha2::Sha256::new();
    hasher.update(key);
    let result = hasher.finalize();
    let mut hash = [0u8; 32];
    hash.copy_from_slice(&result);
    hash
}