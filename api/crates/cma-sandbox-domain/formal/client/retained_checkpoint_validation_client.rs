use cma_sandbox_domain::retained_checkpoint_validation::*;
use cma_sandbox_domain::status::SandboxStatus;
use cma_types::resource_access::digest_rule;
use std::cmp::Ordering;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_checkpoint_history_presence() {
    let empty = checkpoint_history_presence(false, false);
    let orphan = checkpoint_history_presence(false, true);
    let latest = checkpoint_history_presence(true, false);
    let pair = checkpoint_history_presence(true, true);
    assert(empty && !orphan && latest && pair); // checks checkpoint_history_presence_rule with retained_checkpoint_validation_client::check_checkpoint_history_presence in retained_checkpoint_validation::checkpoint_history_rejects_orphan_or_nonincreasing_epoch
}

pub fn check_checkpoint_history_epoch() {
    let missing = checkpoint_history_epoch(None, 4);
    let equal = checkpoint_history_epoch(Some(4), 4);
    let earlier = checkpoint_history_epoch(Some(3), 4);
    let later = checkpoint_history_epoch(Some(5), 4);
    assert(!missing && !equal && !earlier && later); // checks checkpoint_history_epoch_rule with retained_checkpoint_validation_client::check_checkpoint_history_epoch in retained_checkpoint_validation::checkpoint_history_rejects_orphan_or_nonincreasing_epoch
}

pub fn check_rotation_accounting() {
    let empty = rotation_accounting_valid(0, None);
    let count_only = rotation_accounting_valid(1, None);
    let time_only = rotation_accounting_valid(0, Some(Some(0)));
    let malformed = rotation_accounting_valid(1, Some(None));
    let valid = rotation_accounting_valid(1, Some(Some(0)));
    assert(empty && !count_only && !time_only && !malformed && valid); // checks rotation_accounting_rule with retained_checkpoint_validation_client::check_rotation_accounting in retained_checkpoint_validation::rotation_accounting_requires_joint_count_and_parsed_time
}

pub fn check_retirement_archive_digests(good: &str, bad: &str)
    requires digest_rule(good.spec_bytes()), !digest_rule(bad.spec_bytes()),
{
    let valid = retirement_archive_digests(good, good, good);
    let first = retirement_archive_digests(bad, good, good);
    let second = retirement_archive_digests(good, bad, good);
    let third = retirement_archive_digests(good, good, bad);
    assert(valid && !first && !second && !third); // checks retirement_archive_digests_rule with retained_checkpoint_validation_client::check_retirement_archive_digests in retained_checkpoint_validation::retirement_archive_keeps_original_header_digests_and_phase
}

pub fn check_retirement_archive_header() {
    proof { reveal_strlit("original"); reveal_strlit("other"); }
    let valid = retirement_archive_header(1, false, "original", "original");
    let version = retirement_archive_header(2, false, "original", "original");
    let nil = retirement_archive_header(1, true, "original", "original");
    let reencoded = retirement_archive_header(1, false, "other", "original");
    assert(valid && !version && !nil && !reencoded); // checks retirement_archive_header_rule with retained_checkpoint_validation_client::check_retirement_archive_header in retained_checkpoint_validation::retirement_archive_keeps_original_header_digests_and_phase
}

pub fn check_retirement_archive_phase() {
    let held = retirement_archive_phase(SandboxStatus::Retiring, false);
    let unverified = retirement_archive_phase(SandboxStatus::Retired, false);
    let verified = retirement_archive_phase(SandboxStatus::Retired, true);
    let active = retirement_archive_phase(SandboxStatus::Active, true);
    assert(held && !unverified && verified && !active); // checks retirement_archive_phase_rule with retained_checkpoint_validation_client::check_retirement_archive_phase in retained_checkpoint_validation::retirement_archive_keeps_original_header_digests_and_phase
}

pub fn check_checkpoint_record(good: &str, bad: &str)
    requires digest_rule(good.spec_bytes()), !digest_rule(bad.spec_bytes()),
{
    proof { reveal_strlit("object"); reveal_strlit(" "); }
    let valid = checkpoint_record_valid(1, "object", good, good, Some(0));
    let epoch = checkpoint_record_valid(0, "object", good, good, Some(0));
    let object = checkpoint_record_valid(1, " ", good, good, Some(0));
    let archive = checkpoint_record_valid(1, "object", bad, good, Some(0));
    let manifest = checkpoint_record_valid(1, "object", good, bad, Some(0));
    let time = checkpoint_record_valid(1, "object", good, good, None);
    assert(valid && !epoch && !object && !archive && !manifest && !time); // checks checkpoint_record_rule with retained_checkpoint_validation_client::check_checkpoint_record in retained_checkpoint_validation::checkpoint_record_and_conversations_keep_original_evidence
}

pub fn check_checkpoint_conversation(good: &str, bad: &str)
    requires digest_rule(good.spec_bytes()), !digest_rule(bad.spec_bytes()),
{
    proof { reveal_strlit("agent"); reveal_strlit(" "); reveal_strlit("conversation"); }
    let first = checkpoint_conversation_valid("agent", "conversation", good, None, true);
    let next = checkpoint_conversation_valid("agent", "conversation", good, Some(Ordering::Less), true);
    let duplicate = checkpoint_conversation_valid("agent", "conversation", good, Some(Ordering::Less), false);
    let same_agent = checkpoint_conversation_valid("agent", "conversation", good, Some(Ordering::Equal), true);
    let wrong_order = checkpoint_conversation_valid("agent", "conversation", good, Some(Ordering::Greater), true);
    let empty_agent = checkpoint_conversation_valid(" ", "conversation", good, None, true);
    let empty_conversation = checkpoint_conversation_valid("agent", " ", good, None, true);
    let wrong_digest = checkpoint_conversation_valid("agent", "conversation", bad, None, true);
    assert(first && next && !duplicate && !same_agent && !wrong_order && !empty_agent && !empty_conversation && !wrong_digest); // checks checkpoint_conversation_rule with retained_checkpoint_validation_client::check_checkpoint_conversation in retained_checkpoint_validation::checkpoint_record_and_conversations_keep_original_evidence
}

pub fn check_checkpoint_manifest() {
    proof { reveal_strlit("original"); reveal_strlit("other"); }
    let same = checkpoint_manifest_matches("original", "original");
    let changed = checkpoint_manifest_matches("original", "other");
    assert(same && !changed); // checks checkpoint_manifest_rule with retained_checkpoint_validation_client::check_checkpoint_manifest in retained_checkpoint_validation::checkpoint_record_and_conversations_keep_original_evidence
}

pub fn check_checkpoint_framed_length() {
    let empty = checkpoint_framed_length(0);
    let largest = checkpoint_framed_length(u64::MAX as u128);
    let overflow = checkpoint_framed_length(u64::MAX as u128 + 1);
    assert(empty == Some(0u64) && largest == Some(u64::MAX) && overflow.is_none()); // checks checkpoint_framed_length_rule with retained_checkpoint_validation_client::check_checkpoint_framed_length in retained_checkpoint_validation::checkpoint_lengths_keep_unsigned_word_boundary
}

}
