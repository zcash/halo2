//! Solana zk-Wallet using Halo2 zero-knowledge proofs.
//!
//! This module enables private token transfers on Solana by generating
//! Halo2 proofs that validate a transfer without revealing the sender,
//! receiver, or amount. The proof is verifiable on-chain while maintaining
//! full privacy of the underlying transaction.
//!
//! # Overview
//!
//! The wallet operates in two phases:
//!
//! 1. **Prove** — Generate a Halo2 proof that a valid transfer exists
//!    between two commitments (sender and receiver).
//! 2. **Verify** — Verify the proof on-chain using a Solana program.
//!
//! # Privacy Guarantees
//!
//! - **Sender anonymity**: The proof does not reveal the sender's address.
//! - **Receiver anonymity**: The proof does not reveal the receiver's address.
//! - **Amount anonymity**: The proof does not reveal the transfer amount.
//! - **Validity**: The proof guarantees that the transfer respects the
//!   token's balance constraints (no double-spending).
//!
//! # Integration with Solana
//!
//! The proof is serialized as a Solana transaction instruction and verified
//! by the `SolanaZkWallet` program. The program maintains a Merkle tree of
//! commitments and updates it after each verified transfer.
//!
//! # Usage
//!
//! ```no_run
//! use halo2_solana_wallet::{SolanaZkWallet, TransferProof, WalletConfig};
//!
//! let config = WalletConfig::default();
//! let mut wallet = SolanaZkWallet::new(config);
//!
//! let proof = wallet.prove_transfer(
//!     &sender_key,
//!     &receiver_key,
//!     amount,
//! )?;
//!
//! wallet.submit_proof_to_solana(&proof)?;
//! ```
//!
//! # Wallet Address
//!
//! The wallet is associated with the Solana address:
//! `FAAWEA4u4cLYNutkAju4NWxJdmhUKBG6Px8w1oXJVJEJ`
//!
//! This address holds the token and is used as the default recipient
//! for private transfers.

mod config;
mod proof;
mod transaction;
mod wallet;

pub use config::WalletConfig;
pub use proof::{TransferProof, ProofError};
pub use transaction::{SolanaAdapter, TransactionError};
pub use wallet::{SolanaZkWallet, WalletError};

/// The default wallet address associated with this implementation.
pub const DEFAULT_WALLET_ADDRESS: &str =
    "FAAWEA4u4cLYNutkAju4NWxJdmhUKBG6Px8w1oXJVJEJ";

/// Maximum proof size in bytes (fits within Solana's instruction limit).
pub const MAX_PROOF_SIZE: usize = 30_000;

/// Number of commitment bits used for address hashing.
pub const COMMITMENT_BITS: usize = 256;