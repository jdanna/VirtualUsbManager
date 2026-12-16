//! Proxmox VE USB passthrough: read the cluster, move USB devices between
//! VMs, and keep saved servers and device groups. The Tauri app is a thin
//! layer over this crate.

pub mod client;
pub mod error;
pub mod inventory;
pub mod ops;
pub mod secrets;
pub mod spec;
pub mod store;
pub mod tls;

pub use client::{Api, Credentials, PveClient};
pub use error::{Error, Result};
pub use inventory::Inventory;
