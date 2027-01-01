//! Classify a captured response snapshot against its verified advancement.

use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry, AgentOutputCapture};

pub mod rules;

use rules::{advance_disposition, advance_proven, AdvanceDisposition};

// formal: core — Accept only a checked output history of the requested turn. | segment_response_advance::rules::advance_proven
pub fn history_proves_advance(
    before: &Agent,
    after: &Agent,
    turn: Option<u64>,
    rows: &[AgentLogEntry],
) -> bool {
    advance_proven(turn.map(|turn| before.proves_output_advance(after, turn, rows)))
}

// formal: core — Check the domain output history before classifying advancement. | segment_response_advance::rules::advance_proven
pub fn classify(
    before: &Agent,
    after: &Agent,
    turn: Option<u64>,
    rows: &[AgentLogEntry],
) -> SandboxStoreError {
    if history_proves_advance(before, after, turn, rows) {
        SandboxStoreError::CaptureAdvanced
    } else {
        SandboxStoreError::SequenceConflict
    }
}

// formal: core — Project the verified capture disposition into the existing domain errors. | segment_response_advance::rules::advance_disposition
pub fn advance_result(proven: bool, allow_advance: bool) -> Result<(), SandboxStoreError> {
    match advance_disposition(proven, allow_advance) {
        AdvanceDisposition::Continue => Ok(()),
        AdvanceDisposition::CaptureAdvanced => Err(SandboxStoreError::CaptureAdvanced),
        AdvanceDisposition::SequenceConflict => Err(SandboxStoreError::SequenceConflict),
    }
}
