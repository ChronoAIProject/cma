//! Decode stored Sandbox work records and build exact operation fences.

use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{Bson, Document};
use settled_rollback::rules::{terminal_receipt_fence, TerminalReceipt, TerminalReceiptError};

pub mod settled_rollback;

/// Decode the terminal receipt shared by forward publication and rollback replay.
// formal: core — Decode the terminal receipt. | BSON Document | Project the stored fence and digest and render the exact refusal. | work_schema::settled_rollback::rules::terminal_receipt_fence
pub fn sandbox_terminal_receipt_fence(row: &Document) -> Result<Option<i64>, SandboxStoreError> {
    let receipt = match row.get("op_terminal_result") {
        None | Some(Bson::Null) => TerminalReceipt::Absent,
        Some(Bson::Document(receipt)) => TerminalReceipt::Fields {
            fence: match receipt.get("op_fence") {
                Some(Bson::Int32(fence)) => Some(i64::from(*fence)),
                Some(Bson::Int64(fence)) => Some(*fence),
                _ => None,
            },
            digest: receipt.get_str("sha256").ok().map(str::as_bytes),
        },
        Some(_) => TerminalReceipt::Malformed,
    };
    terminal_receipt_fence(receipt).map_err(|error| {
        SandboxStoreError::Corrupt(
            match error {
                TerminalReceiptError::Document => "invalid op_terminal_result document",
                TerminalReceiptError::Fence => "invalid op_terminal_result fence",
                TerminalReceiptError::Digest => "invalid op_terminal_result sha256",
            }
            .into(),
        )
    })
}
