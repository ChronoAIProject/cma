//! Source evidence required for recovery admission.

use crate::{
    agent_log_segments::{
        writer_plan::rollover::SourceFormat, writer_reconcile::rules::optional_digest_matches,
    },
    agent_log_storage::publication_admission::rules::{DigestKind, Fingerprint},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_source_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures recovery_admission_source_rule(source, has_bootstrap, ready)))]
pub fn recovery_admission_source_ready(source: SourceFormat, has_bootstrap: bool) -> bool {
    match source {
        SourceFormat::Legacy => has_bootstrap,
        SourceFormat::Segmented => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures recovery_settlement_source_rule(source, ready)))]
pub fn recovery_settlement_source_ready(source: SourceFormat) -> bool {
    matches!(source, SourceFormat::Segmented)
}

// formal: no decision — Borrow the fixed-width checkpoint witness bytes with the same subtype.
fn checkpoint_fingerprint(bytes: &[u8; 32]) -> Fingerprint<'_> {
    Fingerprint {
        kind: DigestKind::Generic,
        bytes,
    }
}

// formal: core — Compare the optional checkpoint witnesses exactly. | agent_log_segments::writer_reconcile::rules::optional_digest_matches
pub fn recovery_checkpoint_digest_matches(
    observed: Option<&[u8; 32]>,
    prepared: Option<&[u8; 32]>,
) -> bool {
    optional_digest_matches(
        &observed.map(checkpoint_fingerprint),
        &prepared.map(checkpoint_fingerprint),
    )
}
