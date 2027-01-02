use cma_core_store::agent_log_storage::legacy_integrity_rules::{
    after_head, encoded_byte_count, integrity_hash, quarantine_write, HashRefusal,
    LegacyQuarantine, StoredHash,
};
use vstd::prelude::*;

verus! {

pub fn retains_the_exact_encoded_byte_count(value: u64) {
    let decoded = encoded_byte_count(value);
    let zero = encoded_byte_count(0);
    let boundary = encoded_byte_count(usize::MAX as u64);
    let ghost exact = zero == Some(0usize) && boundary == Some(usize::MAX) &&
        (match decoded { Some(bytes) => bytes as int == value as int, None => true })
        && (value as int <= usize::MAX as int ==> decoded.is_some());
    assert(exact); // checks legacy_integrity_byte_count with legacy_integrity_rules_client::retains_the_exact_encoded_byte_count in agent_log_strand_c::legacy_integrity_exact_byte_count_and_quarantine_plan
    assert(value as int > usize::MAX as int ==> decoded.is_none());
}

pub fn empty_head_omits_the_strict_sequence_filter(id: &str) {
    let empty = after_head(id, None);
    let populated = after_head("agent-a", Some(9));
    let ghost exact = empty.identity.0@ == "agent_id"@ && empty.identity.1@ == id@ && empty.sequence.is_none()
        && populated.identity.1@ == "agent-a"@
        && (populated.sequence matches Some((field, cmp, cutoff)) && field@ == "seq"@ && cmp@ == "$gt"@ && cutoff == 9);
    assert(exact); // checks legacy_integrity_after_head with legacy_integrity_rules_client::empty_head_omits_the_strict_sequence_filter in agent_log_strand_c::legacy_integrity_queries_keep_the_original_bounds
}

pub fn quarantine_uses_one_observed_incarnation() {
    let plan = quarantine_write(LegacyQuarantine {
        agent_id: "agent-a", creation_key: "key-a", creation_fingerprint: "fingerprint-a",
        created_at: "observed-time", workspace_id: "workspace-a", observed_head: 19,
    });
    let ghost exact = plan.identity.0@ == "_id"@ && plan.identity.1@ == "agent-a"@
        && plan.creation_key.0@ == "record.creation_key"@ && plan.creation_key.1@ == "key-a"@
        && plan.creation_fingerprint.0@ == "record.creation_fingerprint"@
        && plan.creation_fingerprint.1@ == "fingerprint-a"@
        && plan.created_at.0@ == "record.created_at"@ && plan.created_at.1@ == "observed-time"@
        && plan.workspace.0@ == "record.workspace_id"@ && plan.workspace.1@ == "workspace-a"@
        && plan.minimum_head.0@ == "last_seq"@ && plan.minimum_head.1@ == "$gte"@
        && plan.minimum_head.2 == 19 && plan.update@ == "$set"@
        && plan.quarantine@ == "agent_log_integrity_quarantine_v1"@
        && plan.format.0@ == "format"@ && plan.format.1 == 1
        && plan.reason.0@ == "reason"@ && plan.reason.1@ == "integrity_validation_failed"@
        && plan.observed.0@ == "observed_head"@ && plan.observed.1 == 19;
    assert(exact); // checks legacy_integrity_quarantine with legacy_integrity_rules_client::quarantine_uses_one_observed_incarnation in agent_log_strand_c::legacy_integrity_exact_byte_count_and_quarantine_plan
}

pub fn only_a_complete_generic_digest_is_a_hash(digest: &[u8]) {
    let missing = integrity_hash(StoredHash::Missing);
    let other = integrity_hash(StoredHash::Other);
    let special = integrity_hash(StoredHash::Binary { generic: false, bytes: digest });
    let read = integrity_hash(StoredHash::Binary { generic: true, bytes: digest });
    let ghost exact = missing == Err::<&[u8], HashRefusal>(HashRefusal::Missing)
        && other == Err::<&[u8], HashRefusal>(HashRefusal::NotBinary)
        && special == Err::<&[u8], HashRefusal>(HashRefusal::Shape)
        && (match read { Ok(hash) => hash@ == digest@ && digest@.len() == 32, Err(refusal) => refusal is Shape && digest@.len() != 32 });
    assert(exact); // checks legacy_integrity_hash with legacy_integrity_rules_client::only_a_complete_generic_digest_is_a_hash in agent_log_bson_views::an_integrity_hash_is_a_complete_generic_digest
}

}
