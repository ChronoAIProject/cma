//! Independent use of the retry rules of an Agent Stop or Delete.
use cma_core_store::{
    agent_control_retry::rules::*,
    agent_log_segments::writer_plan::capacity::AppendCapacity,
    agent_log_storage::publication_admission::rules::{DigestKind, Fingerprint},
};
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    status::AgentStatus,
    OpExecPhase,
};
use vstd::prelude::*;

verus! {

proof fn names_differ()
    ensures
        "one"@ != "two"@, "one"@ != "three"@, "two"@ != "three"@, "one"@ != ""@,
{
    reveal_strlit("one"); reveal_strlit("two"); reveal_strlit("three"); reveal_strlit("");
    assert("one"@[0] != "two"@[0]);
    assert("one"@.len() != "three"@.len() && "two"@.len() != "three"@.len() && ""@.len() == 0);
}

fn lease(id: &'static str, kind: MajorOpKind, fence: u64, origin: u64, phase: OpExecPhase) -> (made: LeaseObservation<'static>)
    ensures made.id == id, made.kind == kind, made.owner@ == "one"@, made.fence == fence, made.origin == origin, made.phase == phase,
{
    LeaseObservation { id, kind, fence, owner: "one", until_ms: 0, deadline_ms: 0, phase, origin }
}

fn a_retry_belongs_to_a_stop_or_a_delete() {
    let stop = retry_control(AgentStatus::Stopping, MajorOpKind::StopAgent);
    let delete = retry_control(AgentStatus::Deleting, MajorOpKind::DeleteAgent);
    let crossed = retry_control(AgentStatus::Stopping, MajorOpKind::DeleteAgent);
    let restart = retry_control(AgentStatus::Restarting, MajorOpKind::RestartAgent);
    assert(stop && delete && !crossed && !restart); // checks retry_control_rule with control_retry_client::a_retry_belongs_to_a_stop_or_a_delete in control_retry::only_the_running_stop_or_delete_records_a_retry
}

fn a_retry_needs_a_running_operation() {
    let held = retry_lease(&lease("one", MajorOpKind::StopAgent, 4, 4, OpExecPhase::Executing));
    let unnamed = retry_lease(&lease("", MajorOpKind::StopAgent, 4, 3, OpExecPhase::Executing));
    let begun = retry_lease(&lease("one", MajorOpKind::StopAgent, 4, 0, OpExecPhase::Executing));
    let later = retry_lease(&lease("one", MajorOpKind::StopAgent, 4, 5, OpExecPhase::Executing));
    let claimed = retry_lease(&lease("one", MajorOpKind::StopAgent, 4, 4, OpExecPhase::FencingRollback));
    proof { names_differ(); }
    assert(held && !unnamed && !begun && !later && !claimed); // checks retry_lease_rule with control_retry_client::a_retry_needs_a_running_operation in control_retry::only_the_running_stop_or_delete_records_a_retry
}

fn only_the_present_owner_records_a_retry() {
    let own = retry_owner(Some(RetryOwner { agent: "one", member: "two", epoch: 1 }), "one", "two");
    let none = retry_owner(None, "one", "two");
    let agent = retry_owner(Some(RetryOwner { agent: "three", member: "two", epoch: 1 }), "one", "two");
    let member = retry_owner(Some(RetryOwner { agent: "one", member: "three", epoch: 1 }), "one", "two");
    let epoch = retry_owner(Some(RetryOwner { agent: "one", member: "two", epoch: 0 }), "one", "two");
    proof { names_differ(); }
    assert(own && !none && !agent && !member && !epoch); // checks retry_holder_rule with control_retry_client::only_the_present_owner_records_a_retry in control_retry::only_the_running_stop_or_delete_records_a_retry
}

fn a_failure_class_is_short_and_plain(good: &[u8], capital: &[u8], long: &[u8], empty: &[u8])
    requires
        good@ == seq![97u8, 95u8, 57u8], capital@ == seq![97u8, 65u8], long.len() == 97, empty.len() == 0,
{
    let good = retry_class(good);
    let capital = retry_class(capital);
    let long = retry_class(long);
    let empty = retry_class(empty);
    assert(!class_byte(seq![97u8, 65u8][1]));
    assert(good && !capital && !long && !empty); // checks retry_class_rule with control_retry_client::a_failure_class_is_short_and_plain in control_retry::a_failure_class_is_short_and_plain
}

fn a_retry_continues_its_own_control() {
    let current = lease("one", MajorOpKind::StopAgent, 5, 3, OpExecPhase::Executing);
    let same = same_control(Some(lease("one", MajorOpKind::StopAgent, 4, 3, OpExecPhase::FencingRollback)), &current);
    let none = same_control(None, &current);
    let other = same_control(Some(lease("two", MajorOpKind::StopAgent, 4, 3, OpExecPhase::FencingRollback)), &current);
    let kind = same_control(Some(lease("one", MajorOpKind::DeleteAgent, 4, 3, OpExecPhase::FencingRollback)), &current);
    let origin = same_control(Some(lease("one", MajorOpKind::StopAgent, 4, 2, OpExecPhase::FencingRollback)), &current);
    let newer = same_control(Some(lease("one", MajorOpKind::StopAgent, 6, 3, OpExecPhase::FencingRollback)), &current);
    proof { names_differ(); }
    assert(same && !none && !other && !kind && !origin && !newer); // checks retry_same_control_rule with control_retry_client::a_retry_continues_its_own_control in control_retry::a_retry_continues_its_own_control
}

fn a_wait_has_a_floor_and_a_cap() {
    let floor = retry_wait(0, 0);
    let grown = retry_wait(30_000_000_000, 3);
    let capped = retry_wait(30_000_000_000, 4_000_000_000);
    let longer = retry_wait(600_000_000_000, 2);
    assert(floor == 1_000_000_000 && grown == 240_000_000_000 && capped == 300_000_000_000 && longer == 600_000_000_000); // checks retry_wait_rule with control_retry_client::a_wait_has_a_floor_and_a_cap in control_retry::agent_control_retry_preserves_the_floor_and_cap
}

fn a_wait_starts_at_the_later_time() {
    let now = starts_now(5_000, 5);
    let changed = starts_now(4_999, 5);
    let far = starts_now(u64::MAX, u64::MAX);
    assert(now && !changed && !far); // checks retry_start_rule with control_retry_client::a_wait_starts_at_the_later_time in control_retry::a_wait_starts_at_the_later_time
}

fn the_same_failure_is_written_once() {
    let failed = FailedControl { agent: "one", sequence: 7, kind: MajorOpKind::DeleteAgent, operation: "one", origin: 3, class: "one" };
    let same = failure_repeated(Some(failed), &failed);
    let none = failure_repeated(None, &failed);
    let agent = failure_repeated(Some(FailedControl { agent: "two", ..failed }), &failed);
    let sequence = failure_repeated(Some(FailedControl { sequence: 6, ..failed }), &failed);
    let kind = failure_repeated(Some(FailedControl { kind: MajorOpKind::StopAgent, ..failed }), &failed);
    let operation = failure_repeated(Some(FailedControl { operation: "two", ..failed }), &failed);
    let origin = failure_repeated(Some(FailedControl { origin: 4, ..failed }), &failed);
    let class = failure_repeated(Some(FailedControl { class: "two", ..failed }), &failed);
    proof { names_differ(); }
    assert(same && !none && !agent && !sequence && !kind && !operation && !origin && !class); // checks retry_repeated_rule with control_retry_client::the_same_failure_is_written_once in control_retry::the_same_failure_is_written_once
}

fn a_hold_has_its_own_text() {
    let ledger = FailureText { class: "one", detail: "one" };
    let startup = FailureText { class: "two", detail: "two" };
    let first = failure_detail("one", &ledger, &startup, "three");
    let second = failure_detail("two", &ledger, &startup, "three");
    let other = failure_detail("three", &ledger, &startup, "three");
    proof { names_differ(); }
    assert(first@ == "one"@ && second@ == "two"@ && other@ == "three"@); // checks retry_detail_rule with control_retry_client::a_hold_has_its_own_text in control_retry::a_hold_has_its_own_text
}

fn a_marker_names_a_full_log() {
    let full = capacity_marker(Some("one"), "one");
    let other = capacity_marker(Some("two"), "one");
    let none = capacity_marker(None, "one");
    proof { names_differ(); }
    assert(full && !other && !none); // checks retry_marker_rule with control_retry_client::a_marker_names_a_full_log in control_retry::only_a_full_log_ends_with_a_marker
}

fn a_full_segment_uses_the_reserve() {
    let room = segment_capacity(false, (9_999, 0), (1, 67_108_864));
    let count = segment_capacity(false, (10_000, 0), (1, 0));
    let bytes = segment_capacity(false, (0, 67_108_864), (1, 1));
    let kept = segment_capacity(true, (0, 0), (0, 0));
    assert(room is Normal && count is StopOrFailure && bytes is StopOrFailure && kept is StopOrFailure); // checks retry_segment_rule with control_retry_client::a_full_segment_uses_the_reserve in control_retry::a_full_log_uses_the_reserve
}

fn an_audit_decides_the_legacy_space() {
    let fits = audited_capacity(false, || -> (answer: LegacyAudit<u8>) ensures answer == LegacyAudit::<u8>::Fits { LegacyAudit::Fits });
    let full = audited_capacity(false, || -> (answer: LegacyAudit<u8>) ensures answer == LegacyAudit::<u8>::Full { LegacyAudit::Full });
    let failed = audited_capacity(false, || -> (answer: LegacyAudit<u8>) ensures answer == LegacyAudit::<u8>::Failed(3) { LegacyAudit::Failed(3) });
    let kept = audited_capacity(true, || -> (answer: LegacyAudit<u8>) requires false { LegacyAudit::Fits });
    assert(fits == Ok::<_, u8>(AppendCapacity::Normal) && full == Ok::<_, u8>(AppendCapacity::StopOrFailure) && failed == Err::<AppendCapacity, u8>(3) && kept == Ok::<_, u8>(AppendCapacity::StopOrFailure)); // checks retry_audited_rule with control_retry_client::an_audit_decides_the_legacy_space in control_retry::a_full_log_uses_the_reserve
}

fn a_proof_of_this_agent_expects_a_full_log() {
    let proof = LegacyProof { sequence: 7, revision: 3, bytes: 67_108_864 };
    let full = capacity_expected(false, 7, 3, 1, Some(proof));
    let room = capacity_expected(false, 7, 3, 0, Some(proof));
    let old = capacity_expected(false, 8, 3, 1, Some(proof));
    let changed = capacity_expected(false, 7, 4, 1, Some(proof));
    let entries = capacity_expected(false, 10_000, 3, 0, None);
    let below = capacity_expected(false, 9_999, 3, 1, None);
    let kept = capacity_expected(true, 0, 0, 0, None);
    assert(full && !room && !old && !changed && entries && !below && kept); // checks retry_hint_rule with control_retry_client::a_proof_of_this_agent_expects_a_full_log in control_retry::a_proof_of_this_agent_expects_a_full_log
}

fn a_full_log_keeps_one_marker() {
    let kept = marker_step(AppendCapacity::StopOrFailure, true, 1);
    let new = marker_step(AppendCapacity::StopOrFailure, false, 1);
    let nothing = marker_step(AppendCapacity::StopOrFailure, false, 0);
    let normal = marker_step(AppendCapacity::Normal, true, 1);
    assert(kept is Drop && new is Replace && nothing is Keep && normal is Keep); // checks retry_marker_step_rule with control_retry_client::a_full_log_keeps_one_marker in control_retry::a_full_log_keeps_one_marker
}

fn a_kept_history_needs_a_recent_audit() {
    let repeated = history_kept(0, false, true, true, true);
    let marker = history_kept(1, true, true, true, true);
    let new = history_kept(1, false, true, true, true);
    let retries = history_kept(0, false, false, true, true);
    let logs = history_kept(0, false, true, false, true);
    let old = history_kept(0, false, true, true, false);
    assert(repeated && marker && !new && !retries && !logs && !old); // checks retry_history_rule with control_retry_client::a_kept_history_needs_a_recent_audit in control_retry::a_kept_history_needs_a_recent_audit
}

fn a_stored_retry_names_its_operation() {
    let stored = StoredRetry { operation: Some("one"), origin: Some(3), sequence: Some(7) };
    let same = stored_retry(&stored, "one", 3, 7);
    let operation = stored_retry(&StoredRetry { operation: Some("two"), ..stored }, "one", 3, 7);
    let missing = stored_retry(&StoredRetry { operation: None, ..stored }, "one", 3, 7);
    let origin = stored_retry(&StoredRetry { origin: Some(-3), ..stored }, "one", 3, 7);
    let begun = stored_retry(&StoredRetry { origin: None, ..stored }, "one", 3, 7);
    let sequence = stored_retry(&StoredRetry { sequence: Some(6), ..stored }, "one", 3, 7);
    let ended = stored_retry(&StoredRetry { sequence: None, ..stored }, "one", 3, 7);
    proof { names_differ(); }
    assert(same && !operation && !missing && !origin && !begun && !sequence && !ended); // checks retry_stored_rule with control_retry_client::a_stored_retry_names_its_operation in control_retry::a_stored_retry_names_its_operation
}

fn a_digest_is_kept_with_its_subtype(one: &[u8], two: &[u8])
    requires one@ == seq![1u8], two@ == seq![2u8],
{
    let expected = Fingerprint { kind: DigestKind::Generic, bytes: one };
    let same = digest_kept(Some(Fingerprint { kind: DigestKind::Generic, bytes: one }), &expected);
    let bytes = digest_kept(Some(Fingerprint { kind: DigestKind::Generic, bytes: two }), &expected);
    let subtype = digest_kept(Some(Fingerprint { kind: DigestKind::UserDefined(128), bytes: one }), &expected);
    let none = digest_kept(None, &expected);
    assert(seq![1u8][0] != seq![2u8][0]);
    assert(same && !bytes && !subtype && !none); // checks retry_digest_rule with control_retry_client::a_digest_is_kept_with_its_subtype in control_retry::a_digest_is_kept_with_its_subtype
}

fn a_history_is_proved_by_both_digests(one: &[u8], two: &[u8])
    requires one@ == seq![1u8], two@ == seq![2u8],
{
    let first = Fingerprint { kind: DigestKind::Generic, bytes: one };
    let second = Fingerprint { kind: DigestKind::Generic, bytes: two };
    let same = history_proved(Some(Fingerprint { kind: DigestKind::Generic, bytes: one }), &first, Some(Fingerprint { kind: DigestKind::Generic, bytes: two }), &second, 7, 7);
    let tail = history_proved(Some(Fingerprint { kind: DigestKind::Generic, bytes: two }), &first, Some(Fingerprint { kind: DigestKind::Generic, bytes: two }), &second, 7, 7);
    let head = history_proved(Some(Fingerprint { kind: DigestKind::Generic, bytes: one }), &first, None, &second, 7, 7);
    let old = history_proved(Some(Fingerprint { kind: DigestKind::Generic, bytes: one }), &first, Some(Fingerprint { kind: DigestKind::Generic, bytes: two }), &second, 6, 7);
    assert(seq![1u8][0] != seq![2u8][0]);
    assert(same && !tail && !head && !old); // checks retry_history_proved_rule with control_retry_client::a_history_is_proved_by_both_digests in control_retry::a_digest_is_kept_with_its_subtype
}

fn a_retry_names_the_end_of_its_log() {
    let written = published_end(Some(5u64), Some(3u64));
    let kept = published_end(None, Some(3u64));
    let first = published_end(Some(5u64), None);
    let empty = published_end::<u64>(None, None);
    assert(written == Some(5u64) && kept == Some(3u64) && first == Some(5u64) && empty is None); // checks published_end_rule with control_retry_client::a_retry_names_the_end_of_its_log in control_retry_record::a_retry_names_the_end_of_its_log
}

fn a_retry_needs_all_four_proofs(good: &[u8], empty: &[u8])
    requires retry_class_rule(good@, true), empty@.len() == 0,
{
    let held = lease("one", MajorOpKind::StopAgent, 4, 4, OpExecPhase::Executing);
    let owner = RetryOwner { agent: "one", member: "one", epoch: 1 };
    proof { names_differ(); }
    let all = retry_allowed(AgentStatus::Stopping, &held, Some(owner), "one", good);
    let status = retry_allowed(AgentStatus::Deleting, &held, Some(owner), "one", good);
    let claimed = retry_allowed(AgentStatus::Stopping, &lease("one", MajorOpKind::StopAgent, 4, 4, OpExecPhase::FencingRollback), Some(owner), "one", good);
    let foreign = retry_allowed(AgentStatus::Stopping, &held, Some(RetryOwner { agent: "three", ..owner }), "one", good);
    let class = retry_allowed(AgentStatus::Stopping, &held, Some(owner), "one", empty);
    assert(all && !status && !claimed && !foreign && !class); // checks retry_allowed_rule with control_retry_client::a_retry_needs_all_four_proofs in control_retry::only_the_running_stop_or_delete_records_a_retry
}

fn a_kept_history_needs_the_stored_retry() {
    let both = history_usable(0, false, true, true, true, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(true) { Ok(true) });
    let other = history_usable(0, false, true, true, true, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(false) { Ok(false) });
    let broken = history_usable(0, false, true, true, true, || -> (r: Result<bool, u8>) ensures r == Err::<bool, u8>(3) { Err(3) });
    let old = history_usable(0, false, true, true, false, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(true) { Ok(true) });
    let unread = history_usable(0, false, true, true, false, || -> (r: Result<bool, u8>) ensures r == Err::<bool, u8>(3) { Err(3) });
    assert(both == Ok::<bool, u8>(true) && other == Ok::<bool, u8>(false) && broken == Err::<bool, u8>(3) && old == Ok::<bool, u8>(false) && unread == Ok::<bool, u8>(false)); // checks retry_history_use_rule with control_retry_client::a_kept_history_needs_the_stored_retry in retry_history::an_unproved_summary_leads_to_the_complete_scan
}

proof fn a_kept_history_has_one_answer<E, F: FnOnce() -> Result<bool, E>>(
    entries: usize, marker: bool, retries: bool, logs: bool, recent: bool, stored: F, one: Result<bool, E>, other: Result<bool, E>,
)
    requires
        retry_history_rule(entries, marker, retries, logs, recent, true) ==> cma_core_store::rules::answers_one_result(stored),
        retry_history_use_rule(entries, marker, retries, logs, recent, stored, one),
        retry_history_use_rule(entries, marker, retries, logs, recent, stored, other),
    ensures one == other,
{
}

} // verus!
