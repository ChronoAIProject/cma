//! Admission and resumed-command checks on observed media evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("continuation_policy_spec.rs");

use super::protocol::MediaContinuationKind;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OriginalFile<'a> {
    pub index: u8,
    pub name: &'a String,
    pub media_type: &'a String,
    pub size_bytes: u64,
    pub source_digest: &'a String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredArtifact<'a> {
    pub file: OriginalFile<'a>,
    pub original: bool,
    pub content_digest: &'a str,
    pub text_digest: Option<&'a str>,
}

// Rule — An upload is the original projection of the requested artifact, with exactly the retained file identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures original_artifact_rule(&requested, &stored, result)))]
pub fn matches_original_artifact(requested: OriginalFile<'_>, stored: StoredArtifact<'_>) -> bool {
    stored.original
        && stored.text_digest.is_none()
        && stored.content_digest == requested.source_digest.as_str()
        && stored.file.source_digest == requested.source_digest
        && stored.file.index == requested.index
        && stored.file.name == requested.name
        && stored.file.media_type == requested.media_type
        && stored.file.size_bytes == requested.size_bytes
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredSource<'a> {
    pub has_receipt: bool,
    pub parent_fingerprint: &'a str,
    pub binding_generation: u64,
    pub source_generation: Option<u64>,
    pub source_expires_at: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SourceWindow {
    pub generation: Option<u64>,
    pub expires_at: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ContinuationSource<'a> {
    Supplement {
        parent_fingerprint: &'a str,
        source: SourceWindow,
    },
    Resume {
        binding_generation: u64,
        source: SourceWindow,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContinuationReadiness {
    Ready,
    NotReady,
    Conflict,
    Forbidden,
}

// Rule — A supplement needs a completed upload and the original parent; a resumed command also needs its exact binding revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures continuation_source_rule(&stored, &requested, result)))]
pub fn continuation_readiness(
    stored: StoredSource<'_>,
    requested: ContinuationSource<'_>,
) -> ContinuationReadiness {
    match requested {
        ContinuationSource::Supplement {
            parent_fingerprint,
            source,
        } => {
            if !stored.has_receipt {
                ContinuationReadiness::NotReady
            } else if source.generation != stored.source_generation
                || source.expires_at != stored.source_expires_at
                || parent_fingerprint != stored.parent_fingerprint
            {
                ContinuationReadiness::Conflict
            } else {
                ContinuationReadiness::Ready
            }
        }
        ContinuationSource::Resume {
            binding_generation,
            source,
        } => {
            if stored.has_receipt
                && binding_generation == stored.binding_generation
                && source.generation == stored.source_generation
                && source.expires_at == stored.source_expires_at
            {
                ContinuationReadiness::Ready
            } else {
                ContinuationReadiness::Forbidden
            }
        }
    }
}

// Rule — A supplement descriptor must name the addressed attachment index.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures supplement_index_rule(requested, descriptor, result)))]
pub fn supplement_index_matches(requested: u8, descriptor: u8) -> bool {
    requested == descriptor
}

// Rule — A present rendered digest must describe the exact canonical input bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rendered_digest_rule(expected, computed, result)))]
pub fn rendered_digest_matches(expected: Option<&str>, computed: &str) -> bool {
    expected == Some(computed)
}

// Rule — Build the canonical slot from the decimal attachment index and the exact artifact kind label.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_slot_rule(index, kind, &result)))]
pub fn artifact_slot(index: &str, kind: MediaContinuationKind) -> String {
    let separator = ":";
    let mut slot = index.to_string();
    slot.push_str(separator);
    slot.push_str(kind.as_str());
    slot
}

// Rule — Accept only the slot that identifies this attachment and artifact kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_slot_match_rule(index, kind, observed, result)))]
pub fn artifact_slot_matches(index: &str, kind: MediaContinuationKind, observed: &str) -> bool {
    artifact_slot(index, kind).as_str() == observed
}

// Rule — Append only text content, preserving the prefix and the exact next part.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures append_continuation_rule(old(text)@, final(text)@, part, result)))]
pub fn append_continuation_text(text: &mut String, part: Option<&str>) -> bool {
    if let Some(part) = part {
        text.push_str(part);
        true
    } else {
        false
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ContinuationProofCheck<'a, Proof> {
    Ordinary,
    Validate(&'a Proof),
}

// Rule — Check the exact retained continuation proof when present. An ordinary command needs no source check.
#[cfg_attr(verus_keep_ghost, verus_spec(check => ensures retained_continuation_proof_rule(proof, check)))]
pub fn continuation_proof_check<Proof>(proof: Option<&Proof>) -> ContinuationProofCheck<'_, Proof> {
    match proof {
        None => ContinuationProofCheck::Ordinary,
        Some(proof) => ContinuationProofCheck::Validate(proof),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SourceGuardFailure {
    Unavailable,
    NotReady,
    Refused,
}

// Rule — Retry only an unavailable source or a source that is not ready.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures source_guard_retry_rule(error, result)))]
pub fn retry_source_guard(error: SourceGuardFailure) -> bool {
    matches!(
        error,
        SourceGuardFailure::Unavailable | SourceGuardFailure::NotReady
    )
}

// Rule — Only transient unavailability can retry an attachment writer's source check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures upload_source_guard_retry_rule(error, result)))]
pub fn retry_upload_source_guard(error: SourceGuardFailure) -> bool {
    matches!(error, SourceGuardFailure::Unavailable)
}
