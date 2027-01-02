pub mod collection_decision_proofs {
    pub use super::decisions::*;
    pub use super::collection_encoding::*;
}
use crate::byte_sink::{be_u64, framed_u64};
use vstd::utf8::encode_utf8;
pub mod collection_field_proofs {
    pub use super::collection_fields::{cursor_valid, identifier, valid_operation};
}

verus! {
#[verifier::prophetic]
pub open spec fn collection_row_matches<A, E, G, F: Fn(&A, &E, &G) -> bool>(
    authority: &[A], evidence: &[E], groups: &[G], check: F, i: int,
) -> bool {
    check.ensures((&authority@[i], &evidence@[i], &groups@[i]), true)
}

#[verifier::prophetic]
pub open spec fn one_answer_per_collection_row<A, E, G, F: Fn(&A, &E, &G) -> bool>(
    authority: &[A], evidence: &[E], groups: &[G], check: F,
) -> bool {
    (authority@.len() == evidence@.len() && authority@.len() == groups@.len()) ==> forall |i: int|
        0 <= i < authority@.len() ==> #[trigger] collection_row_has_one_answer(authority, evidence, groups, check, i)
}

#[verifier::prophetic]
pub open spec fn collection_row_has_one_answer<A, E, G, F: Fn(&A, &E, &G) -> bool>(
    authority: &[A], evidence: &[E], groups: &[G], check: F, i: int,
) -> bool {
    let args = (&authority@[i], &evidence@[i], &groups@[i]);
    &&& check.requires(args)
    &&& (collection_row_matches(authority, evidence, groups, check, i) <==> !check.ensures(args, false))
}

#[verifier::prophetic]
pub open spec fn collection_rows_rule<A, E, G, F: Fn(&A, &E, &G) -> bool>(
    authority: &[A], evidence: &[E], groups: &[G], check: F, accepted: bool,
) -> bool {
    accepted == (authority@.len() == evidence@.len() && authority@.len() == groups@.len()
        && forall |i: int| 0 <= i < authority@.len()
            ==> #[trigger] collection_row_matches(authority, evidence, groups, check, i))
}

#[verifier::prophetic]
pub open spec fn collection_check_has_one_answer<F: FnOnce() -> bool>(check: F) -> bool {
    check.requires(()) && (check.ensures((), true) <==> !check.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn collection_checks_have_one_answer<N: FnOnce() -> bool, L: FnOnce() -> bool>(
    first: bool, next: N, last: L,
) -> bool {
    &&& first ==> collection_check_has_one_answer(next)
    &&& first && next.ensures((), true) ==> collection_check_has_one_answer(last)
}

#[verifier::prophetic]
pub open spec fn collection_checks_rule<N: FnOnce() -> bool, L: FnOnce() -> bool>(
    first: bool, next: N, last: L, accepted: bool,
) -> bool {
    accepted == (first && next.ensures((), true) && last.ensures((), true))
}

pub open spec fn collection_group_rule(group: &CollectionGroup) -> bool {
    use crate::bounded_text::bounded_text_rule;
    match group {
        CollectionGroup::Agent { agent_id } => bounded_text_rule(agent_id@, 256, false),
        CollectionGroup::Worktree { workspace, name } => bounded_text_rule(workspace@, 256, false) && bounded_text_rule(name@, 256, false),
    }
}
pub open spec fn group_shapes_rule(groups: Seq<CollectionGroup>) -> bool {
    groups.len() <= 64 && forall |i: int| 0 <= i < groups.len() ==> collection_group_rule(&(#[trigger] groups[i]))
}
pub open spec fn same_cursor_rule(left: &Option<String>, right: &Option<String>) -> bool {
    match (left,right) {
        (None,None) => true,
        (Some(a),Some(b)) => a@ == b@,
        _ => false,
    }
}
pub open spec fn page_fields_rule(page: &LedgerCandidatePageV1) -> bool {
    use crate::runtime_ledger_maintenance::ledger_binding_rule;
    &&& page.format@ == "runtime-ledger-candidates-v1"@
    &&& ledger_binding_rule(&page.binding).is_ok()
    &&& page.active_revision > 0
    &&& collection_fields::collection_cursor_rule(&page.cursor)
    &&& collection_fields::collection_cursor_rule(&page.next_cursor)
    &&& if page.complete { page.next_cursor is None } else { page.next_cursor is Some && !same_cursor_rule(&page.cursor, &page.next_cursor) }
}
pub open spec fn request_fields_rule(request: &CollectionRequest) -> bool {
    use crate::runtime_ledger_maintenance::ledger_binding_rule;
    &&& request.format@ == "runtime-ledger-authority-request-v1"@
    &&& crate::canonical_uuid::canonical_uuid_rule(vstd::utf8::encode_utf8(request.operation_id@))
    &&& ledger_binding_rule(&request.binding).is_ok()
    &&& request.active_revision > 0
    &&& digest_text_rule(request.page_sha256@)
    &&& request.groups@.len() > 0
}
pub open spec fn digest_text_rule(text: Seq<char>) -> bool {
    let bytes = vstd::utf8::encode_utf8(text);
    bytes.len() == 64 && forall |i: int| 0 <= i < bytes.len() ==> (48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102)
}
pub open spec fn bytes_less(left: Seq<u8>, right: Seq<u8>) -> bool {
    (left.len() < right.len() && forall |i: int| 0 <= i < left.len() ==> #[trigger] left[i] == right[i])
    || exists |i: int| 0 <= i < left.len() && i < right.len() && #[trigger] left[i] < right[i]
        && forall |j: int| 0 <= j < i ==> #[trigger] left[j] == right[j]
}
pub open spec fn ordered_keys_rule(keys: Seq<String>) -> bool {
    forall |i: int| 0 < i < keys.len() ==> bytes_less(vstd::utf8::encode_utf8(keys[i-1]@), vstd::utf8::encode_utf8((#[trigger] keys[i])@))
}
pub open spec fn revision_rule(revision: &LedgerResourceRevisionV1) -> bool {
    revision.revision > 0 && digest_text_rule(revision.resource_sha256@)
}
pub open spec fn revision_order(left: LedgerResourceRevisionV1, right: LedgerResourceRevisionV1) -> bool {
    bytes_less(vstd::utf8::encode_utf8(left.resource_sha256@), vstd::utf8::encode_utf8(right.resource_sha256@))
}
pub open spec fn revisions_ascending_at(revisions: Seq<LedgerResourceRevisionV1>, i: int) -> bool {
    revision_order(revisions[i-1], revisions[i])
}
pub open spec fn revisions_rule(revisions: Seq<LedgerResourceRevisionV1>) -> bool {
    &&& 1 <= revisions.len() <= 256
    &&& forall |i: int| 0 <= i < revisions.len() ==> revision_rule(&(#[trigger] revisions[i]))
    &&& forall |i: int| 0 < i < revisions.len() ==> #[trigger] revisions_ascending_at(revisions, i)
}
pub open spec fn groups_equal(left: &CollectionGroup, right: &CollectionGroup) -> bool {
    match (left, right) {
        (CollectionGroup::Agent { agent_id: a }, CollectionGroup::Agent { agent_id: b }) => a@ == b@,
        (CollectionGroup::Worktree { workspace: a, name: n }, CollectionGroup::Worktree { workspace: b, name: m }) => a@ == b@ && n@ == m@,
        _ => false,
    }
}
pub open spec fn page_has_group(groups: Seq<CollectionGroup>, group: &CollectionGroup) -> bool {
    exists |i: int| 0 <= i < groups.len() && groups_equal(&(#[trigger] groups[i]), group)
}
pub open spec fn page_matches_rule(request: &CollectionRequest, page: &LedgerCandidatePageV1, digest: Seq<char>) -> bool {
    &&& request.page_sha256@ == digest
    &&& request.active_revision == page.active_revision
    &&& forall |i: int| 0 <= i < request.groups@.len() ==> page_has_group(page.groups@, &(#[trigger] request.groups@[i]))
}
pub open spec fn batch_fields_rule(observation: &CollectionObservation, request: &CollectionRequest, request_hash: Seq<char>) -> bool {
    &&& observation.format@ == "runtime-ledger-authority-batch-v1"@
    &&& observation.request_sha256@ == request_hash
    &&& observation.groups@.len() == request.groups@.len() == observation.evidence@.len()
    &&& 1 <= observation.dependencies_read <= 256
    &&& 1 <= observation.source_bytes <= 16777216
}
pub open spec fn revision_pair_equal(left: Seq<LedgerResourceRevisionV1>, right: Seq<LedgerResourceRevisionV1>, i: int) -> bool {
    left[i].revision == right[i].revision && left[i].resource_sha256@ == right[i].resource_sha256@
}
pub open spec fn revisions_equal(left: Seq<LedgerResourceRevisionV1>, right: Seq<LedgerResourceRevisionV1>) -> bool {
    left.len() == right.len() && forall |i: int| 0 <= i < left.len() ==> #[trigger] revision_pair_equal(left, right, i)
}
pub open spec fn evidence_fields_rule(authority: &LedgerGroupAuthorityV1, evidence: &LedgerGroupEvidenceV1, request: &CollectionRequest, group_key: Seq<char>, request_hash: Seq<char>, binding_hash: Seq<char>, hash: Seq<char>) -> bool {
    use crate::runtime_ledger_maintenance::ledger_binding_comparison_rule;
    &&& authority.format@ == "runtime-ledger-group-authority-v1"@
    &&& ledger_binding_comparison_rule(&authority.binding, &request.binding).is_ok()
    &&& authority.group_key@ == group_key
    &&& authority.sandbox_revision == request.binding.sandbox_revision
    &&& authority.observation_sha256@ == hash
    &&& authority.evidence_reference@ == "sha256:"@ + hash
    &&& evidence.format@ == "runtime-ledger-group-evidence-v1"@
    &&& evidence.request_sha256@ == request_hash
    &&& evidence.binding_sha256@ == binding_hash
    &&& evidence.group_key@ == authority.group_key@
    &&& evidence.sandbox_revision == authority.sandbox_revision
    &&& revisions_equal(evidence.resource_revisions@, authority.resource_revisions@)
    &&& evidence.observed_at@ == authority.observed_at@
    &&& evidence.decision == authority.decision
    &&& digest_text_rule(evidence.source_sha256@)
}
pub open spec fn candidate_wire_size_rule(length: usize) -> bool { length <= 2097152 }
pub open spec fn request_wire_size_rule(length: usize) -> bool { length <= 65536 }
pub open spec fn observation_wire_size_rule(length: usize) -> bool { length <= 4194304 }
pub open spec fn retain_checked_rule<T>(value: T, checked: bool, result: Option<T>) -> bool { result == if checked { Some(value) } else { None } }
pub open spec fn accept_page_rule(page: LedgerCandidatePageV1, accepted: &LedgerBindingV1, checked: bool, result: Option<LedgerCandidatePageV1>) -> bool { result == if checked && crate::runtime_ledger_maintenance::ledger_binding_comparison_rule(&page.binding, accepted).is_ok() { Some(page) } else { None } }
pub open spec fn digest_reference_rule(reference: Seq<char>, hash: Seq<char>, result: bool) -> bool { result == (reference == "sha256:"@ + hash) }

pub open spec fn group_bytes(group: &CollectionGroup) -> Seq<u8> {
    use crate::runtime_ledger_retirement::{retired_agent_bytes, retired_worktree_bytes};
    match group {
        CollectionGroup::Agent { agent_id } => retired_agent_bytes(agent_id@),
        CollectionGroup::Worktree { workspace, name } => retired_worktree_bytes(workspace@, name@),
    }
}
pub open spec fn encode_group_rule(before: Seq<u8>, after: Seq<u8>, group: &CollectionGroup) -> bool { after =~= before + group_bytes(group) }
pub open spec fn group_hash_prefix(keys: Seq<String>, count: nat) -> Seq<u8>
    decreases count
{
    if count == 0 { Seq::empty() } else { group_hash_prefix(keys, (count - 1) as nat) + framed_u64(encode_utf8(keys[count - 1]@)) }
}
pub open spec fn collection_bytes(request: &CollectionRequest, binding_hash: Seq<char>, keys: Seq<String>) -> Seq<u8> {
    b"chrono.runtime.ledger.collection.request.v1\0"@ + framed_u64(encode_utf8(request.format@))
        + framed_u64(encode_utf8(request.operation_id@)) + framed_u64(encode_utf8(request.page_sha256@))
        + framed_u64(encode_utf8(binding_hash)) + be_u64(request.active_revision) + group_hash_prefix(keys, keys.len())
}
pub open spec fn encode_collection_rule(before: Seq<u8>, after: Seq<u8>, request: &CollectionRequest, binding_hash: Seq<char>, keys: Seq<String>) -> bool { after =~= before + collection_bytes(request, binding_hash, keys) }
pub open spec fn encode_group_hashes_rule(before: Seq<u8>, after: Seq<u8>, keys: Seq<String>) -> bool { after =~= before + group_hash_prefix(keys, keys.len()) }
}
