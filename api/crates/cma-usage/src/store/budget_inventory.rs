//! Read-only inventory of retained model-budget turn records.
use crate::budget_parent::TurnRecord;
use mongodb::bson::Document;
use sha2::{Digest, Sha256};
use std::time::Duration;

#[cfg(unix)]
pub mod cli;
mod projection;
mod receipt;
mod snapshot;

pub use projection::{exact_saved, linkage, InventoryAgent};
pub use receipt::{observe, CompleteInventory, InventoryScope, ObservationPorts};
pub use snapshot::{read, Scan};

pub const INVALID: &str = "turn_inventory_invalid_record";
pub const LIMIT: &str = "turn_inventory_limit_exceeded";
pub const READ: &str = "turn_inventory_read_failed";
pub const TURN_COLLECTION: &str = "model_budget_reservations";

pub type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy)]
pub struct Limits {
    pub page_size: u32,
    pub rows: usize,
    pub pages: usize,
    pub source_bytes: usize,
    pub output_bytes: usize,
    pub timeout: Duration,
}

impl Default for Limits {
    // formal: no decision — Construct the existing fixed inventory limits.
    fn default() -> Self {
        Self {
            page_size: 128,
            rows: 100_000,
            pages: 4096,
            source_bytes: 64 * 1024 * 1024,
            output_bytes: 16 * 1024 * 1024,
            timeout: Duration::from_secs(60),
        }
    }
}

pub struct ReadPorts<'a> {
    pub decode_parent: fn(&Document) -> Option<TurnRecord>,
    pub decode_agent: fn(&Document) -> Option<InventoryAgent>,
    pub quarantine_field: &'a str,
    #[cfg(feature = "test-support")]
    pub after_page: Option<&'a dyn PageHook>,
}

impl<'a> ReadPorts<'a> {
    // formal: no decision — Supply the original decoders, with no page hook in the normal reader.
    pub fn new(
        decode_parent: fn(&Document) -> Option<TurnRecord>,
        decode_agent: fn(&Document) -> Option<InventoryAgent>,
        quarantine_field: &'a str,
    ) -> Self {
        Self {
            decode_parent,
            decode_agent,
            quarantine_field,
            #[cfg(feature = "test-support")]
            after_page: None,
        }
    }
}

#[cfg(feature = "test-support")]
#[async_trait::async_trait]
pub trait PageHook: Send + Sync {
    // formal: no decision — The default page observation succeeds without effects.
    async fn after_page(&self, _page: usize) -> Result<()> {
        Ok(())
    }
}

#[cfg(feature = "test-support")]
#[async_trait::async_trait]
impl PageHook for () {}

// formal: blocked — The sha2 Digest implementation hashes the exact BSON and JSON bytes used by the inventory. | retained_inventory_digest_hashes_exact_bytes
pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_inventory_digest_hashes_exact_bytes() {
        assert_eq!(
            digest(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_ne!(digest(b"abc"), digest(b"abc\n"));
    }
}
