//! Definitions that move to `cma-core-store`.

use super::*;

pub(super) fn require_readable_open(document: Option<&Document>) -> Result<(), SandboxStoreError> {
    let Some(document) = document else {
        return Ok(());
    };
    match super::super::admission_control::from_document(document) {
        Ok(control) if control.operator_stop.is_none() => Ok(()),
        // Unreadable control fails closed for Fresh work only. Admitted work
        // never calls this operator-only gate.
        _ => Err(SandboxStoreError::AdmissionPaused),
    }
}
