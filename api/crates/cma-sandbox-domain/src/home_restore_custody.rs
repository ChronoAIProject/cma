//! Check the storage generation that authorizes replacing a present Home.

use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_restore_custody_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxHomeRestoreEvidenceKind {
    Gone,
    Deleting,
    Unbound,
    Present,
    Unreadable,
}

/// A present or unbound Home requires an attestation for the exact observed storage generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restore_replacement_rule(evidence, attested, observed, result)))]
pub fn restore_replacement_allowed(
    evidence: SandboxHomeRestoreEvidenceKind,
    attested: Option<&str>,
    observed: Option<&str>,
) -> bool {
    if !matches!(
        evidence,
        SandboxHomeRestoreEvidenceKind::Present | SandboxHomeRestoreEvidenceKind::Unbound
    ) {
        return true;
    }
    match (attested, observed) {
        (Some(attested), Some(observed)) => attested == observed,
        _ => false,
    }
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "SandboxHomeRestoreEvidenceKind",
    rename = "SandboxHomeRestoreEvidenceKind",
    rename_all = "snake_case"
)]
enum RestoreEvidenceKindWire {
    Gone,
    Deleting,
    Unbound,
    Present,
    Unreadable,
}

impl Serialize for SandboxHomeRestoreEvidenceKind {
    // formal: no decision — Serde encodes the matching variant using the original tag.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        RestoreEvidenceKindWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for SandboxHomeRestoreEvidenceKind {
    // formal: no decision — Serde decodes the original tag into the matching variant.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        RestoreEvidenceKindWire::deserialize(deserializer)
    }
}
