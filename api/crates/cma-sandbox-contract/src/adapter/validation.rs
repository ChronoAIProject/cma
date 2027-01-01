use crate::error::{AdapterError, Result};

// formal: core — Refuse the original missing context sequence before reconnecting. | adapter::default_rules::retained_context_admitted
pub(super) fn require_admitted_context(operation_sequence: u64) -> Result<()> {
    if !super::default_rules::retained_context_admitted(operation_sequence) {
        return Err(unsupported(
            "context recovery requires an admitted operation",
        ));
    }
    Ok(())
}

// formal: no decision — Keep the supplied message in the original unsupported error.
pub(super) fn unsupported(detail: &str) -> AdapterError {
    AdapterError::Unsupported(detail.into())
}
