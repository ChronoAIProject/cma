//! Decode stored Sandbox work records and build exact operation fences.

use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{Bson, Document};
use settled_rollback::rules::{terminal_receipt_fence, TerminalReceipt, TerminalReceiptError};

mod checkpoint_capture;
mod legacy_work_step;
pub mod numbered_phase;
pub mod settled_rollback;

/// Renewed work authority started with version three.
pub const RENEWED_VERSION: i64 = 3;
/// Version four is the first envelope that may contain the strict warm
/// installation proof. Older renewed readers must refuse it before decoding.
pub const PREPARED_VERSION: i64 = 4;
/// The Sandbox record contains authoritative image-selection provenance.
pub const RUNTIME_IMAGE_ORIGIN_VERSION: i64 = 6;
/// An explicitly selected image can carry managed Machine release authority.
pub const MANAGED_MACHINE_ORIGIN_VERSION: i64 = 7;

pub use checkpoint_capture::normalize_checkpoint_capture;
pub use checkpoint_capture::rules as checkpoint_capture_rules;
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
