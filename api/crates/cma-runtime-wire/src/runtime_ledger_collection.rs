//! Bounded collector observations. Wire data never grants effect authority.
use sha2::{Digest, Sha256};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

mod collection_fields;
mod collection_wire;
use collection_fields::{cursor_valid, identifier, valid_operation};
#[cfg(verus_keep_ghost)]
include!("runtime_ledger_collection_spec.rs");

use crate::byte_sink::{append_u64, field_u64, ByteSink};
use crate::runtime_ledger_maintenance::{valid_sha256, LedgerBindingV1};
use crate::runtime_ledger_retirement::{encode_retired_agent, encode_retired_worktree};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const COLLECTION_FORMAT: &str = "runtime-ledger-authority-request-v1";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_COLLECTION_GROUPS: usize = 64;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_COLLECTION_DEPENDENCIES: usize = 256;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_COLLECTION_CANDIDATE_BYTES: usize = 2 * 1024 * 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_COLLECTION_REQUEST_BYTES: usize = 64 * 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_COLLECTION_OBSERVATION_BYTES: usize = 4 * 1024 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CollectionGroup {
    Agent { agent_id: String },
    Worktree { workspace: String, name: String },
}

impl CollectionGroup {
    // formal: core — Hash the exact group variant frame through sha2. | runtime_ledger_collection::collection_encoding::encode_group_key
    pub fn key(&self) -> String {
        let mut hash = Sha256::new();
        collection_encoding::encode_group_key(self, &mut hash);
        crate::byte_sink::digest_hex(&hash.finalize().into())
    }

    // Rule — Validate every identifier of the selected group.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == collection_group_rule(self)))]
    pub fn validate(&self) -> bool {
        match self {
            Self::Agent { agent_id } => identifier(agent_id.as_str()),
            Self::Worktree { workspace, name } => {
                identifier(workspace.as_str()) && identifier(name.as_str())
            }
        }
    }
}

/// A produces this under its operation gate. A stale revision invalidates the
/// cursor; an empty group vector is not itself the end-of-inventory marker.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone)]
pub struct LedgerCandidatePageV1 {
    pub format: String,
    pub binding: LedgerBindingV1,
    pub active_revision: u64,
    pub cursor: Option<String>,
    pub next_cursor: Option<String>,
    pub groups: Vec<CollectionGroup>,
    pub complete: bool,
}

impl LedgerCandidatePageV1 {
    // formal: core — Bound the original JSON bytes and retain the decoded page only after its validation and the accepted binding agree. | runtime_ledger_collection::decisions::accept_page
    pub fn decode_for(bytes: &[u8], accepted: &LedgerBindingV1) -> Option<Self> {
        if !candidate_wire_size(bytes.len()) {
            return None;
        }
        let page: Self = serde_json::from_slice(bytes).ok()?;
        let checked = page.validate();
        accept_page(page, accepted, checked)
    }

    // formal: core — Check the proved page fields and group validity before applying the JSON serialization size boundary. | runtime_ledger_collection::decisions::page_fields_valid
    pub fn validate(&self) -> bool {
        page_fields_valid(self)
            && groups_valid(&self.groups)
            && serde_json::to_vec(self).is_ok_and(|b| candidate_wire_size(b.len()))
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone)]
pub struct CollectionRequest {
    pub format: String,
    /// Independent of the worker claim; retries retain this exact identity.
    pub operation_id: String,
    pub binding: LedgerBindingV1,
    pub active_revision: u64,
    pub page_sha256: String,
    pub groups: Vec<CollectionGroup>,
}

impl CollectionRequest {
    // formal: core — Reject over-limit lengths before serde_json::from_slice; retain only a validated decoded record. | runtime_ledger_collection::decisions::retain_if
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if !request_wire_size(bytes.len()) {
            return None;
        }
        let value: Self = serde_json::from_slice(bytes).ok()?;
        let checked = value.validate();
        retain_if(value, checked)
    }

    // formal: core — Check the proved request fields and group validity before applying the JSON serialization size boundary. | runtime_ledger_collection::decisions::request_fields_valid
    pub fn validate(&self) -> bool {
        request_fields_valid(self)
            && groups_valid(&self.groups)
            && serde_json::to_vec(self).is_ok_and(|b| request_wire_size(b.len()))
    }

    /// Verify the original candidate bytes and the independently accepted binding.
    // formal: core — Validate the request and accepted binding, decode the page, hash its original bytes and check the proved page match. | runtime_ledger_collection::decisions::page_matches
    pub fn matches_page(&self, bytes: &[u8], accepted: &LedgerBindingV1) -> bool {
        if !self.validate() || self.binding.validate_for(accepted).is_err() {
            return false;
        }
        let Some(page) = LedgerCandidatePageV1::decode_for(bytes, accepted) else {
            return false;
        };
        page_matches(
            self,
            &page,
            &crate::byte_sink::digest_hex(&Sha256::digest(bytes).into()),
        )
    }

    /// Structured request identity is domain separated and length prefixed.
    /// Exact original observation bytes use a separate byte fingerprint.
    // formal: core — Validate the request, compute its binding and group digests using sha2, then hash the proved request frame. | runtime_ledger_collection::collection_encoding::encode_collection
    pub fn fingerprint(&self) -> Option<String> {
        if !self.validate() {
            return None;
        }
        let mut hash = Sha256::new();
        let binding = self.binding.binding_sha256().ok()?;
        let keys: Vec<String> = self.groups.iter().map(CollectionGroup::key).collect();
        collection_encoding::encode_collection(self, &binding, &keys, &mut hash);
        Some(crate::byte_sink::digest_hex(&hash.finalize().into()))
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedgerGroupDecisionV1 {
    SettledDeleted,
    RetainLive,
    RetainUnknown,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerResourceRevisionV1 {
    pub resource_sha256: String,
    pub revision: u64,
}

/// This is deliberately distinct from the old whole-hierarchy snapshot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone)]
pub struct LedgerGroupAuthorityV1 {
    pub format: String,
    pub binding: LedgerBindingV1,
    pub group_key: String,
    pub sandbox_revision: u64,
    pub resource_revisions: Vec<LedgerResourceRevisionV1>,
    pub observed_at: String,
    pub observation_sha256: String,
    pub decision: LedgerGroupDecisionV1,
    pub evidence_reference: String,
}

/// Retain these exact bytes alongside their reference. Never recanonicalize an
/// incoming artifact and call the new encoding the original evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone)]
pub struct LedgerGroupEvidenceV1 {
    pub format: String,
    pub request_sha256: String,
    pub binding_sha256: String,
    pub group_key: String,
    pub sandbox_revision: u64,
    pub resource_revisions: Vec<LedgerResourceRevisionV1>,
    pub source_sha256: String,
    pub observed_at: String,
    pub decision: LedgerGroupDecisionV1,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone)]
pub struct CollectionObservation {
    pub format: String,
    pub request_sha256: String,
    pub groups: Vec<LedgerGroupAuthorityV1>,
    pub evidence: Vec<Vec<u8>>,
    pub dependencies_read: u64,
    pub source_bytes: u64,
}

impl CollectionObservation {
    // formal: core — Reject over-limit lengths before serde_json::from_slice; retain only a validated decoded record. | runtime_ledger_collection::decisions::retain_if
    pub fn decode_for(bytes: &[u8], request: &CollectionRequest) -> Option<Self> {
        if !observation_wire_size(bytes.len()) {
            return None;
        }
        let observation: Self = serde_json::from_slice(bytes).ok()?;
        let checked = observation.validate_for(request);
        retain_if(observation, checked)
    }

    // formal: core — Require a valid batch, every aligned row, and the encoded size in order. | runtime_ledger_collection::decisions::collection_checks_pass
    pub fn validate_for(&self, request: &CollectionRequest) -> bool {
        let Some(request_hash) = request.fingerprint() else {
            return false;
        };
        let Ok(binding_sha256) = request.binding.binding_sha256() else {
            return false;
        };
        collection_checks_pass(
            batch_fields_valid(self, request, &request_hash),
            || collection_rows_valid(
                &self.groups,
                &self.evidence,
                &request.groups,
                |authority, bytes, group| {
                    if !observation_wire_size(bytes.len()) {
                        return false;
                    }
                    let Ok(evidence) = serde_json::from_slice::<LedgerGroupEvidenceV1>(bytes)
                    else {
                        return false;
                    };
                    let hash = crate::byte_sink::digest_hex(&Sha256::digest(bytes).into());
                    collection_checks_pass(
                        evidence_fields_valid(
                            authority,
                            &evidence,
                            request,
                            &group.key(),
                            &request_hash,
                            &binding_sha256,
                            &hash,
                        ),
                        || time::OffsetDateTime::parse(
                            &evidence.observed_at,
                            &time::format_description::well_known::Rfc3339,
                        ).is_ok(),
                        || revisions_valid(&evidence.resource_revisions),
                    )
                },
            ),
            || serde_json::to_vec(self).is_ok_and(|b| observation_wire_size(b.len())),
        )
    }
}

mod decisions {
    use super::*;
    // Rule — Require every collection check in order and stop at the first refusal.
    #[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
        requires collection_checks_have_one_answer(first, next, last),
        ensures collection_checks_rule(first, next, last, accepted),
    ))]
    pub fn collection_checks_pass(
        first: bool,
        next: impl FnOnce() -> bool,
        last: impl FnOnce() -> bool,
    ) -> bool {
        first && next() && last()
    }

    // Rule — Every authority row, retained evidence and request group at the same position must pass the row check.
    #[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
        requires one_answer_per_collection_row(authority, evidence, groups, check),
        ensures collection_rows_rule(authority, evidence, groups, check, accepted),
    ))]
    pub fn collection_rows_valid<A, E, G>(
        authority: &[A],
        evidence: &[E],
        groups: &[G],
        check: impl Fn(&A, &E, &G) -> bool,
    ) -> bool {
        if authority.len() != evidence.len() || authority.len() != groups.len() {
            return false;
        }
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant index <= authority.len(),
                authority.len() == evidence.len(), authority.len() == groups.len(),
                one_answer_per_collection_row(authority, evidence, groups, check),
                forall |i: int| 0 <= i < index ==> collection_row_matches(authority, evidence, groups, check, i),
            decreases authority.len() - index,
        ))]
        while index < authority.len() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(collection_row_has_one_answer(authority, evidence, groups, check, index as int));
            }
            let accepted = check(&authority[index], &evidence[index], &groups[index]);
            if !accepted {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(!collection_row_matches(authority, evidence, groups, check, index as int));
                }
                return false;
            }
            index += 1;
        }
        true
    }

    // Rule — Require the candidate format, a valid binding, positive revision, and consistent cursor progression.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == page_fields_rule(page)))]
    pub fn page_fields_valid(page: &LedgerCandidatePageV1) -> bool {
        page.format.as_str() == "runtime-ledger-candidates-v1"
            && page.binding.validate().is_ok()
            && page.active_revision > 0
            && cursor_valid(&page.cursor)
            && cursor_valid(&page.next_cursor)
            && page.complete != page.next_cursor.is_some()
            && (page.complete || !same_cursor(&page.cursor, &page.next_cursor))
    }
    // Rule — Require the collection format, canonical operation identity, binding, positive revision, page digest and at least one group.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == request_fields_rule(request)))]
    pub fn request_fields_valid(request: &CollectionRequest) -> bool {
        request.format.as_str() == COLLECTION_FORMAT
            && valid_operation(request.operation_id.as_str())
            && request.binding.validate().is_ok()
            && request.active_revision > 0
            && valid_sha256(request.page_sha256.as_str())
            && !request.groups.is_empty()
    }
    // Rule — Accept the exact original page digest and positive snapshot revision only if every requested group appears in the decoded page.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == page_matches_rule(source_request, page, digest@)))]
    pub fn page_matches(
        source_request: &CollectionRequest,
        page: &LedgerCandidatePageV1,
        digest: &str,
    ) -> bool {
        source_request.page_sha256.as_str() == digest
            && source_request.active_revision == page.active_revision
            && source_request.groups.iter().all(
                #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == page_has_group(page.groups@, group)))]
                |group| contains_group(&page.groups, group),
            )
    }
    // Rule — Require the exact request identity, one authority and evidence per requested group, and bounded positive read counts.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == batch_fields_rule(observation, request, request_hash@)))]
    pub fn batch_fields_valid(
        observation: &CollectionObservation,
        request: &CollectionRequest,
        request_hash: &str,
    ) -> bool {
        observation.format.as_str() == "runtime-ledger-authority-batch-v1"
            && observation.request_sha256.as_str() == request_hash
            && observation.groups.len() == request.groups.len()
            && observation.groups.len() == observation.evidence.len()
            && 0 < observation.dependencies_read
            && observation.dependencies_read <= MAX_COLLECTION_DEPENDENCIES as u64
            && 0 < observation.source_bytes
            && observation.source_bytes <= 16 * 1024 * 1024
    }
    // Rule — Accept candidate artifacts up to and including 2 MiB.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == candidate_wire_size_rule(length)))]
    pub fn candidate_wire_size(length: usize) -> bool {
        length <= MAX_COLLECTION_CANDIDATE_BYTES
    }
    // Rule — Accept requests up to and including 64 KiB.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == request_wire_size_rule(length)))]
    pub fn request_wire_size(length: usize) -> bool {
        length <= MAX_COLLECTION_REQUEST_BYTES
    }
    // Rule — Accept observations and per-group evidence up to and including 4 MiB.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == observation_wire_size_rule(length)))]
    pub fn observation_wire_size(length: usize) -> bool {
        length <= MAX_COLLECTION_OBSERVATION_BYTES
    }

    // Rule — Retain exactly the supplied decoded value when its validation succeeds.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retain_checked_rule(value, checked, result)))]
    pub fn retain_if<T>(value: T, checked: bool) -> Option<T> {
        if checked {
            Some(value)
        } else {
            None
        }
    }

    // Rule — Retain the decoded page only after its own validation and exact agreement with the accepted binding.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures accept_page_rule(page, accepted, checked, result)))]
    pub fn accept_page(
        page: LedgerCandidatePageV1,
        accepted: &LedgerBindingV1,
        checked: bool,
    ) -> Option<LedgerCandidatePageV1> {
        let keep = checked && page.binding.validate_for(accepted).is_ok();
        retain_if(page, keep)
    }

    // Rule — Exact agreement on group variant and all group identifiers.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == groups_equal(left, right)))]
    pub fn group_equal(left: &CollectionGroup, right: &CollectionGroup) -> bool {
        match (left, right) {
            (CollectionGroup::Agent { agent_id: a }, CollectionGroup::Agent { agent_id: b }) => {
                a.as_str() == b.as_str()
            }
            (
                CollectionGroup::Worktree {
                    workspace: a,
                    name: n,
                },
                CollectionGroup::Worktree {
                    workspace: b,
                    name: m,
                },
            ) => a.as_str() == b.as_str() && n.as_str() == m.as_str(),
            _ => false,
        }
    }

    // Rule — A page contains a group exactly when one entry has the same variant and identifiers.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == page_has_group(groups@, group)))]
    pub fn contains_group(groups: &[CollectionGroup], group: &CollectionGroup) -> bool {
        groups.iter().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == groups_equal(entry, group)))]
        |entry| group_equal(entry, group),
    )
    }

    // Rule — Every per-resource revision must agree in length, order, key, and number.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == revisions_equal(left@, right@)))]
    pub fn same_revisions(
        left: &[LedgerResourceRevisionV1],
        right: &[LedgerResourceRevisionV1],
    ) -> bool {
        if left.len() != right.len() {
            return false;
        }
        let mut i = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= left.len(), left.len() == right.len(),
        forall |j: int| 0 <= j < i ==> #[trigger] revision_pair_equal(left@, right@, j),
        decreases left.len() - i
    ))]
        while i < left.len() {
            if !same_revision_pair_at(left, right, i) {
                return false;
            }
            i += 1;
        }
        true
    }

    // Rule — Compare the exact two revisions at the selected valid index.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => requires index < left.len(), index < right.len(), ensures result == revision_pair_equal(left@, right@, index as int)))]
    pub fn same_revision_pair_at(
        left: &[LedgerResourceRevisionV1],
        right: &[LedgerResourceRevisionV1],
        index: usize,
    ) -> bool {
        left[index].revision == right[index].revision
            && left[index].resource_sha256.as_str() == right[index].resource_sha256.as_str()
    }

    // Rule — Compare the byte identities of the adjacent revisions in strict ascending order.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => requires 0 < index < revisions.len(), ensures result == revisions_ascending_at(revisions@, index as int)))]
    pub fn ascending_revision_pair(revisions: &[LedgerResourceRevisionV1], index: usize) -> bool {
        let previous = revisions[index - 1].resource_sha256.as_str();
        let current = revisions[index].resource_sha256.as_str();
        byte_order(previous.as_bytes(), current.as_bytes())
    }

    // Rule — Use the exact textual sha256 reference prefix followed by the supplied digest.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures digest_reference_rule(reference@, hash@, result)))]
    pub fn digest_reference_matches(reference: &str, hash: &str) -> bool {
        let mut expected = String::new();
        expected.push_str("sha256:");
        expected.push_str(hash);
        reference == expected.as_str()
    }

    // Rule — Bind every authority/evidence field to the exact accepted request, group identity, and original evidence digest.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == evidence_fields_rule(authority, evidence, request, group_key@, request_hash@, binding_hash@, hash@)))]
    pub fn evidence_fields_valid(
        authority: &LedgerGroupAuthorityV1,
        evidence: &LedgerGroupEvidenceV1,
        request: &CollectionRequest,
        group_key: &str,
        request_hash: &str,
        binding_hash: &str,
        hash: &str,
    ) -> bool {
        authority.format.as_str() == "runtime-ledger-group-authority-v1"
            && authority.binding.validate_for(&request.binding).is_ok()
            && authority.group_key.as_str() == group_key
            && authority.sandbox_revision == request.binding.sandbox_revision
            && authority.observation_sha256.as_str() == hash
            && digest_reference_matches(authority.evidence_reference.as_str(), hash)
            && evidence.format.as_str() == "runtime-ledger-group-evidence-v1"
            && evidence.request_sha256.as_str() == request_hash
            && evidence.binding_sha256.as_str() == binding_hash
            && evidence.group_key.as_str() == authority.group_key.as_str()
            && evidence.sandbox_revision == authority.sandbox_revision
            && same_revisions(&evidence.resource_revisions, &authority.resource_revisions)
            && evidence.observed_at.as_str() == authority.observed_at.as_str()
            && matches!(
                (evidence.decision, authority.decision),
                (
                    LedgerGroupDecisionV1::SettledDeleted,
                    LedgerGroupDecisionV1::SettledDeleted
                ) | (
                    LedgerGroupDecisionV1::RetainLive,
                    LedgerGroupDecisionV1::RetainLive
                ) | (
                    LedgerGroupDecisionV1::RetainUnknown,
                    LedgerGroupDecisionV1::RetainUnknown
                )
            )
            && valid_sha256(evidence.source_sha256.as_str())
    }

    // formal: core — Verify group shapes, then compute the retained SHA-256 keys and compare their exact order. | runtime_ledger_collection::decisions::group_shapes_valid
    pub fn groups_valid(groups: &[CollectionGroup]) -> bool {
        if !group_shapes_valid(groups) {
            return false;
        }
        let keys: Vec<String> = groups.iter().map(CollectionGroup::key).collect();
        ordered_keys(&keys)
    }

    // Rule — At most 64 groups, each with the exact identifiers of its kind.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == group_shapes_rule(groups@)))]
    pub fn group_shapes_valid(groups: &[CollectionGroup]) -> bool {
        groups.len() <= MAX_COLLECTION_GROUPS && groups.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == collection_group_rule(group)))]
        |group| group.validate(),
    )
    }

    // Rule — The byte strings in a list are strictly ascending in UTF-8 byte order.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == ordered_keys_rule(keys@)))]
    pub fn ordered_keys(keys: &[String]) -> bool {
        let mut index = 1;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        1 <= index,
        index <= if keys.len() == 0 { 1 } else { keys.len() },
        forall |i: int| 0 < i < index && i < keys.len() ==> bytes_less(vstd::utf8::encode_utf8(keys@[i - 1]@), vstd::utf8::encode_utf8((#[trigger] keys@[i])@)),
        decreases keys.len() - index
    ))]
        while index < keys.len() {
            let previous = keys[index - 1].as_str();
            let current = keys[index].as_str();
            if !byte_order(previous.as_bytes(), current.as_bytes()) {
                return false;
            }
            index += 1;
        }
        true
    }

    // Rule — Compare complete byte strings in lexicographical order, with a proper prefix first.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == bytes_less(left@, right@)))]
    pub fn byte_order(left: &[u8], right: &[u8]) -> bool {
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= left.len(), index <= right.len(),
        forall |i: int| 0 <= i < index ==> #[trigger] left@[i] == right@[i],
        decreases left.len() - index
    ))]
        while index < left.len() && index < right.len() {
            if left[index] < right[index] {
                return true;
            }
            if left[index] > right[index] {
                return false;
            }
            index += 1;
        }
        left.len() < right.len()
    }

    // Rule — Between one and 256 positive revisions, each with a canonical digest and strict resource-key order.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == revisions_rule(revisions@)))]
    pub fn revisions_valid(revisions: &[LedgerResourceRevisionV1]) -> bool {
        if revisions.is_empty() || revisions.len() > MAX_COLLECTION_DEPENDENCIES {
            return false;
        }
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= revisions.len(),
        1 <= revisions.len() <= 256,
        forall |i: int| 0 <= i < index ==> revision_rule(&(#[trigger] revisions@[i])),
        forall |i: int| 0 < i < index ==> #[trigger] revisions_ascending_at(revisions@, i),
        decreases revisions.len() - index
    ))]
        while index < revisions.len() {
            let item = &revisions[index];
            if item.revision == 0 || !valid_sha256(item.resource_sha256.as_str()) {
                return false;
            }
            if index > 0 && !ascending_revision_pair(revisions, index) {
                return false;
            }
            index += 1;
        }
        true
    }

    // Rule — Compare optional cursor text without normalizing it.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == same_cursor_rule(left, right)))]
    pub fn same_cursor(left: &Option<String>, right: &Option<String>) -> bool {
        match (left, right) {
            (None, None) => true,
            (Some(left), Some(right)) => left.as_str() == right.as_str(),
            _ => false,
        }
    }
}

pub(crate) use decisions::byte_order;
use decisions::*;

mod collection_encoding {
    use super::*;

    // Rule — Dispatch to the exact Agent or Worktree retirement key frame.
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_group_rule(old(sink).written(), final(sink).written(), group)))]
    pub fn encode_group_key(group: &CollectionGroup, sink: &mut impl ByteSink) {
        match group {
            CollectionGroup::Agent { agent_id } => encode_retired_agent(agent_id.as_str(), sink),
            CollectionGroup::Worktree { workspace, name } => {
                encode_retired_worktree(workspace.as_str(), name.as_str(), sink)
            }
        }
    }

    // Rule — Write the request format, operation, original page digest, binding digest, revision and group digests in the retained order.
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_collection_rule(old(sink).written(), final(sink).written(), request, binding_hash@, keys@)))]
    pub fn encode_collection(
        request: &CollectionRequest,
        binding_hash: &str,
        keys: &[String],
        sink: &mut impl ByteSink,
    ) {
        sink.append(b"chrono.runtime.ledger.collection.request.v1\0");
        field_u64(sink, request.format.as_str());
        field_u64(sink, request.operation_id.as_str());
        field_u64(sink, request.page_sha256.as_str());
        field_u64(sink, binding_hash);
        append_u64(sink, request.active_revision);
        encode_group_hashes(keys, sink);
    }

    // Rule — Append each group digest as its original length-prefixed string, preserving group order.
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_group_hashes_rule(old(sink).written(), final(sink).written(), keys@)))]
    pub fn encode_group_hashes(keys: &[String], sink: &mut impl ByteSink) {
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
            index <= keys.len(),
            sink.written() == old(sink).written() + group_hash_prefix(keys@, index as nat),
            decreases keys.len() - index
        ))]
        while index < keys.len() {
            field_u64(sink, keys[index].as_str());
            index += 1;
        }
    }
}

#[cfg(test)]
#[path = "runtime_ledger_collection_tests.rs"]
mod tests;
