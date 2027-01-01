//! Decode stored Sandbox work records and build exact operation fences.

use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{Bson, Document};
use settled_rollback::rules::{terminal_receipt_fence, TerminalReceipt, TerminalReceiptError};

pub mod active_receiver;
pub mod active_receiver_renewal;
mod checkpoint_capture;
pub mod envelope;
mod legacy_work_step;
pub mod numbered_phase;
pub mod settled_rollback;
pub mod writer_floor;

pub use checkpoint_capture::normalize_checkpoint_capture;
pub use checkpoint_capture::rules as checkpoint_capture_rules;
pub use envelope::{
    MANAGED_MACHINE_ORIGIN_VERSION, PREPARED_VERSION, RENEWED_VERSION, RUNTIME_IMAGE_ORIGIN_VERSION,
};
pub use legacy_work_step::rules as historical_step_rules;
pub use legacy_work_step::strip_historical_sandbox_work_step;

/// Decode the terminal receipt shared by forward publication and rollback replay.
// formal: core — Decode the terminal receipt. | BSON Document | Project the stored fence and digest and render the exact refusal. | work_schema::settled_rollback::rules::terminal_receipt_fence
pub fn sandbox_terminal_receipt_fence(row: &Document) -> Result<Option<i64>, SandboxStoreError> {
    let receipt = match row.get("op_terminal_result") {
        None | Some(Bson::Null) => TerminalReceipt::Absent,
        Some(Bson::Document(receipt)) => TerminalReceipt::Fields {
            fence: settled_rollback::bson_i64(receipt, "op_fence"),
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
