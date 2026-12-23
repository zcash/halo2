//! # halo2_proofs

#![no_std]
#![cfg_attr(docsrs, feature(doc_cfg))]
// The actual lints we want to disable.
#![allow(clippy::op_ref, clippy::many_single_char_names)]
#![deny(rustdoc::broken_intra_doc_links)]
#![deny(missing_debug_implementations)]
#![deny(missing_docs)]
#![deny(unsafe_code)]
// Without `std` the `dev` module is not built, so the crate-private accessors
// that only `dev` uses are dead. Builds with `std` keep the lint.
#![cfg_attr(not(feature = "std"), allow(dead_code))]

#[macro_use]
extern crate alloc;

#[cfg(any(feature = "std", test))]
extern crate std;

pub mod arithmetic;
pub mod circuit;
pub use pasta_curves as pasta;
mod multicore;
pub mod plonk;
pub mod poly;
pub mod transcript;

#[cfg(any(feature = "std", test))]
#[cfg_attr(docsrs, doc(cfg(feature = "std")))]
pub mod dev;
mod helpers;
