use vstd::prelude::*;
use cma_conversation_service::managed_refresh::rules::{
    guidance, guidance_entry, refresh_commit, refresh_cooldown, refresh_failure, refresh_guidance,
    refresh_parent, refresh_pending, refresh_receipt, refresh_replay_intent, refresh_replay_record,
    refresh_source, refresh_text_equal, refresh_writer_operation, refresh_writer_parent,
    RefreshAdmission, RefreshCommit, RefreshReplayIntent, RefreshReplayRecord, RefreshSource,
};
use cma_conversation_service::settings_replay::rules::SettingFields;
use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;
use cma_sandbox_domain::status::SandboxStatus;

verus! {

pub fn check_refresh_text_equal(expected: Option<&str>, observed: Option<&str>) {
    let absent = refresh_text_equal(None, None);
    assert(absent); // checks refresh_text_equal_rule with managed_refresh_client::check_refresh_text_equal in managed_refresh::replay_requires_the_complete_retained_context
    let empty = refresh_text_equal(Some(""), None);
    assert(!empty);
    let actual = refresh_text_equal(expected, observed);
    assert(actual && expected is Some ==> observed is Some && expected->Some_0@ == observed->Some_0@);
}

pub fn check_refresh_replay_record(expected: RefreshReplayRecord<'_>, observed: RefreshReplayRecord<'_>) {
    let example = RefreshReplayRecord {
        sequence: 3, generation: 7, turn: 9, delivery: AgentOperationDelivery::RecoveryRequired,
        fenced_at: "fenced", confirmed_at: None, observed_at: None, failed_at: Some("failed"),
        failure: Some(("code", "detail", "failed")),
    };
    let original = refresh_replay_record(example, example);
    assert(original); // checks refresh_replay_record_rule with managed_refresh_client::check_refresh_replay_record in managed_refresh::replay_requires_the_complete_retained_context
    let changed = refresh_replay_record(example, RefreshReplayRecord { turn: 10, ..example });
    assert(!changed);
    let actual = refresh_replay_record(expected, observed);
    if actual {
        assert(expected.sequence == observed.sequence);
        assert(expected.turn == observed.turn);
        assert(expected.delivery == observed.delivery);
    }
}

pub fn check_refresh_replay_intent(
    expected: RefreshReplayIntent<'_>, observed: RefreshReplayIntent<'_>,
) {
    let example = RefreshReplayIntent {
        origin: Some("transport"), revision: 13, receipt: "receipt", guidance: "guide",
        prior_guidance: &[],
        settings: SettingFields { model: "model", effort: 0, permission: 0, prompt: None },
        working_directory: Some("/project"),
    };
    let original = refresh_replay_intent(example, example);
    assert(original); // checks refresh_replay_intent_rule with managed_refresh_client::check_refresh_replay_intent in managed_refresh::replay_requires_the_complete_retained_context
    let changed = refresh_replay_intent(example, RefreshReplayIntent { working_directory: None, ..example });
    assert(!changed);
    let actual = refresh_replay_intent(expected, observed);
    if actual {
        assert(expected.prior_guidance@.len() == observed.prior_guidance@.len());
        assert forall|i: int| 0 <= i < expected.prior_guidance@.len() implies
            (#[trigger] expected.prior_guidance@[i])@ == observed.prior_guidance@[i]@ by {};
        assert(expected.receipt@ == observed.receipt@);
        assert(expected.guidance@ == observed.guidance@);
    }
}

pub fn check_refresh_writer_parent<C>(
    owner: &str, other: &str, status: SandboxStatus, checkpoint: Option<&C>,
) {
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    let changed = refresh_writer_parent("owner", "other", SandboxStatus::Active, None::<&u64>);
    assert(!changed); // checks refresh_writer_parent_rule with managed_refresh_client::check_refresh_writer_parent in managed_refresh::managed_writer_refuses_a_changed_parent_or_operation
    let current = refresh_writer_parent("owner", "owner", SandboxStatus::Active, None::<&u64>);
    assert(current);
    let actual = refresh_writer_parent(owner, other, status, checkpoint);
    assert(actual <==> owner@ == other@ && status is Active && checkpoint is None);
}

pub fn check_refresh_writer_operation(
    sequence: u64, operation: Option<(u64, AgentOperationDelivery, bool)>,
) {
    let wrong_sequence = refresh_writer_operation(
        20, Some((21, AgentOperationDelivery::DispatchFenced, true)),
    );
    assert(!wrong_sequence); // checks refresh_writer_operation_rule with managed_refresh_client::check_refresh_writer_operation in managed_refresh::managed_writer_refuses_a_changed_parent_or_operation
    let current = refresh_writer_operation(
        20, Some((20, AgentOperationDelivery::DispatchFenced, true)),
    );
    assert(current);
    let actual = refresh_writer_operation(sequence, operation);
    if actual {
        assert(operation is Some);
        assert(operation->Some_0.0 == sequence);
        assert(operation->Some_0.1 is DispatchFenced);
        assert(operation->Some_0.2);
    }
}

pub fn check_refresh_receipt<R>(origin: &str, receipt: Option<R>) {
    let transport = refresh_receipt(RefreshSource::Transport(origin), Some(37u64));
    assert(transport == Some((37u64, Some(origin)))); // checks refresh_receipt_rule with managed_refresh_client::check_refresh_receipt in managed_refresh::managed_refresh_keeps_receipt_and_selected_origin
    let context = refresh_receipt(RefreshSource::Context, Some(41u64));
    assert(context == Some((41u64, None)));
    let absent = refresh_receipt::<u64>(RefreshSource::Transport(origin), None);
    assert(absent is None);
    let actual = refresh_receipt(RefreshSource::Transport(origin), receipt);
    assert(match actual { Some((received, recorded)) => receipt == Some(received) && recorded == Some(origin), None => receipt is None });
}

pub fn check_refresh_parent<P>(guard: P, queued: bool) {
    let immediate = refresh_parent(17u64, false);
    assert(immediate == Some(17)); // checks refresh_parent_rule with managed_refresh_client::check_refresh_parent in managed_refresh::managed_refresh_dispatches_only_after_the_original_admission
    let deferred = refresh_parent(17u64, true);
    assert(deferred is None);
    let actual = refresh_parent(&guard, queued);
    assert(match actual { Some(current) => current == &guard && !queued, None => queued });
}

pub fn check_refresh_commit<E>(admission: Result<(), RefreshAdmission<E>>) {
    let conflict = refresh_commit::<u64>(Err(RefreshAdmission::Conflict));
    assert(conflict is Retry); // checks refresh_commit_rule with managed_refresh_client::check_refresh_commit in managed_refresh::managed_refresh_dispatches_only_after_the_original_admission
    let committed = refresh_commit::<u64>(Ok(()));
    assert(committed is Dispatch);
    let failed = refresh_commit(Err(RefreshAdmission::Refused(17u64)));
    assert(failed == RefreshCommit::Return(17));
    let actual = refresh_commit(admission);
    assert(actual is Dispatch <==> admission is Ok);
    assert(actual is Retry <==> admission == Err(RefreshAdmission::Conflict));
    assert(match actual { RefreshCommit::Return(error) => admission == Err(RefreshAdmission::Refused(error)), _ => true });
}

pub fn check_refresh_guidance(pinned: Option<&str>, requested: &str) {
    proof { reveal_strlit(""); reveal_strlit("requested"); }
    let empty_pin = refresh_guidance(Some(""), "requested");
    assert(empty_pin@.len() == 0); // checks refresh_guidance_rule with managed_refresh_client::check_refresh_guidance in managed_refresh::managed_refresh_keeps_pinned_guidance_before_validation
    let fallback = refresh_guidance(None, "requested");
    assert(fallback@ == "requested"@);
    let result = refresh_guidance(pinned, requested);
    assert(pinned is Some ==> pinned == Some(result));
    assert(pinned is None ==> result == requested);
}

pub fn check_refresh_source(origin: Option<&str>) {
    let absent = refresh_source(None);
    assert(absent is Context);
    let present = refresh_source(Some("service"));
    assert(match present { RefreshSource::Transport(value) => value@ == "service"@, _ => false }); // checks refresh_source_rule with managed_refresh_client::check_refresh_source in managed_refresh::refresh_preserves_the_origin_of_its_readiness_receipt
    let exact = refresh_source(origin);
    assert(match exact { RefreshSource::Transport(value) => origin == Some(value),
        RefreshSource::Context => origin is None });
}

pub fn check_refresh_revision(settled: u64, requested: u64) {
    let equal = refresh_pending(7, 7);
    let prior = refresh_pending(7, 6);
    let newer = refresh_pending(7, 8);
    let actual = refresh_pending(settled, requested);
    assert(!equal && !prior && newer && (actual <==> settled < requested)); // checks refresh_pending_rule with managed_refresh_client::check_refresh_revision in managed_refresh::managed_refresh_keeps_boundary_and_cooldown
}

pub fn check_refresh_failure(requested: u64, previous: Option<u64>, delivery: AgentOperationDelivery) {
    let exact = refresh_failure(8, Some(8), AgentOperationDelivery::PreWriteFailed);
    let stale = refresh_failure(8, Some(7), AgentOperationDelivery::PreWriteFailed);
    let ambiguous = refresh_failure(8, Some(8), AgentOperationDelivery::RecoveryRequired);
    let other = refresh_failure(8, None, AgentOperationDelivery::PreWriteFailed);
    let actual = refresh_failure(requested, previous, delivery);
    assert(exact && !stale && !ambiguous && !other && (actual ==> previous == Some(requested) && delivery is PreWriteFailed)); // checks refresh_failure_rule with managed_refresh_client::check_refresh_failure in managed_refresh::managed_refresh_keeps_boundary_and_cooldown
}

pub fn check_guidance(revision: Option<u64>, text: &[u8], prior: &[String]) {
    let sample: &[u8] = &[120u8];
    let blank: &[u8] = &[];
    let none: &[String] = &[];
    proof {
        assert(guidance_entry(blank, none, 0).len() == 0);
        assert forall|i: int| 0 <= i <= none@.len() implies
            0 < (#[trigger] guidance_entry(sample, none, i)).len() <= 16384
            && forall|j: int| 0 <= j < guidance_entry(sample, none, i).len() ==>
                (#[trigger] guidance_entry(sample, none, i)[j]) != 0 by {
            assert(i == 0);
        }
    }
    let accepted = guidance(Some(1), sample, none);
    let refused = guidance(None, blank, none);
    let unset = guidance(Some(0), sample, none);
    let observed = guidance(revision, text, prior);
    proof { assert(guidance_entry(text, prior, 0) == text@); }
    assert(accepted && !refused && !unset && (observed ==> revision != Some(0u64) && 0 < text@.len() <= 16384 && prior@.len() <= 8)); // checks guidance_rule with managed_refresh_client::check_guidance in managed_refresh::managed_refresh_keeps_boundary_and_cooldown
}

pub fn check_refresh_cooldown(times: Option<(u64, u64)>) {
    let still_wait = refresh_cooldown(Some((100, 129)));
    let can_retry = refresh_cooldown(Some((100, 130)));
    let no_time = refresh_cooldown(None);
    let observed = refresh_cooldown(times);
    assert(still_wait && !can_retry && !no_time && (observed ==> times is Some && ((times->Some_0).1 as int) < (times->Some_0).0 as int + 30)); // checks refresh_cooldown_rule with managed_refresh_client::check_refresh_cooldown in managed_refresh::managed_refresh_keeps_boundary_and_cooldown
}


pub fn check_refresh_replay_authorized(
    record: RefreshReplayRecord<'_>,
    intent: RefreshReplayIntent<'_>,
    activity: cma_conversation_service::managed_refresh::rules::RefreshReplayActivity,
) {
    use cma_conversation_service::managed_refresh::rules::{refresh_replay_authorized, RefreshReplayActivity};
    use cma_sandbox_domain::status::AgentStatus;
    let original = Some((record, intent));
    let stopped = RefreshReplayActivity {
        owner_current: true,
        status: AgentStatus::Ready,
        stop_requested: true,
        work_settled: true,
        active_turn: None,
    };
    let denied = refresh_replay_authorized(stopped, original, original);
    assert(!denied); // checks refresh_replay_authorized_rule with managed_refresh_client::check_refresh_replay_authorized in managed_refresh::replay_needs_the_current_owner_and_settled_agent
    let ready = RefreshReplayActivity { stop_requested: false, ..stopped };
    let accepted = refresh_replay_authorized(ready, original, original);
    assert(accepted);
    let result = refresh_replay_authorized(activity, original, original);
    assert(result ==> activity.owner_current && activity.status is Ready && activity.work_settled && activity.active_turn is None);
}


pub fn retained_refresh_has_the_original_context() {
    use cma_conversation_service::managed_refresh::rules::{project_retained_refresh, RetainedRefresh};
    let settings = 23u64;
    let incoming = RetainedRefresh::Context {
        origin: Some("service origin"),
        receipt: "receipt",
        revision: 11,
        guidance: "new instructions",
        prior_guidance: &[],
        settings: &settings,
        working_directory: None,
    };
    let request = project_retained_refresh(incoming);
    let absent = project_retained_refresh(RetainedRefresh::<u64>::Other);
    assert(absent is None && request is Some && request->Some_0.origin == Some("service origin") && request->Some_0.working_directory is None && request->Some_0.revision == 11 && request->Some_0.settings == &settings); // checks retained_refresh_projection_rule with managed_refresh_client::retained_refresh_has_the_original_context in managed_refresh::refresh_writer_preserves_the_retained_request_and_sequence
}

pub fn check_refresh_write_request(record: Option<cma_conversation_service::managed_refresh::rules::RefreshRequest<'_, u64>>) {
    use cma_conversation_service::managed_refresh::rules::{refresh_write_request, RefreshRequest};
    let settings = 23u64;
    let request = RefreshRequest {
        origin: None, receipt: "ready", revision: 11, guidance: "policy",
        prior_guidance: &[], settings: &settings, working_directory: Some("workspace"),
    };
    let sent = refresh_write_request(Some(request), 4);
    assert(sent is Some && (sent->Some_0).1 == 4); // checks refresh_write_request_rule with managed_refresh_client::check_refresh_write_request in managed_refresh::refresh_writer_preserves_the_retained_request_and_sequence
    assert((sent->Some_0).0.revision == 11 && (sent->Some_0).0.settings == &settings);
    let absent = refresh_write_request(None::<RefreshRequest<'_, u64>>, 4);
    assert(absent is None);
    let request = refresh_write_request(record, 8);
    assert(request is Some ==> (request->Some_0).1 == 8 && record == Some((request->Some_0).0));
}


pub fn check_refresh_replay_reply(reply: cma_conversation_service::managed_refresh::rules::RefreshReplayReply<u64>) {
    use cma_conversation_service::managed_refresh::rules::{
        refresh_replay_reply, RefreshReplayDisposition, RefreshReplayReply,
    };
    let changed = refresh_replay_reply(RefreshReplayReply::<u64>::IdentityChanged);
    assert(changed == Ok(RefreshReplayDisposition::Retire)); // checks refresh_replay_reply_rule with managed_refresh_client::check_refresh_replay_reply in managed_refresh::refresh_replay_retires_only_the_prewrite_identity_conflict
    let acknowledged = refresh_replay_reply(RefreshReplayReply::<u64>::Confirmed);
    assert(acknowledged == Ok(RefreshReplayDisposition::Confirm));
    let refused = refresh_replay_reply(RefreshReplayReply::Failed(29u64));
    assert(refused == Err(29u64));
    let result = refresh_replay_reply(reply);
    assert(result == Ok(RefreshReplayDisposition::Retire) ==> reply is IdentityChanged);
}


pub fn check_refresh_replay_revision(sequence: u64, observed: Option<(u64, Option<u64>)>) {
    use cma_conversation_service::managed_refresh::rules::refresh_replay_revision;
    let wrong = refresh_replay_revision(3, Some((4, Some(18))));
    assert(wrong is None); // checks refresh_replay_revision_rule with managed_refresh_client::check_refresh_replay_revision in managed_refresh::refresh_settlement_requires_the_retained_sequence
    let exact = refresh_replay_revision(3, Some((3, Some(18))));
    assert(exact == Some(18u64));
    let next = refresh_replay_revision(sequence, observed);
    assert(next is Some ==> observed == Some((sequence, next)));
}


pub fn check_refresh_preflight(settled: u64, requested: u64, idle: bool) {
    use cma_conversation_service::managed_refresh::rules::refresh_preflight;
    let busy = refresh_preflight(4, 5, false);
    assert(!busy); // checks refresh_preflight_rule with managed_refresh_client::check_refresh_preflight in managed_refresh::refresh_requires_new_idle_work_and_valid_settings
    let valid = refresh_preflight(4, 5, true);
    assert(valid);
    let accepted = refresh_preflight(settled, requested, idle);
    assert(accepted ==> idle && requested > settled);
}

pub fn check_refresh_settings_ready(observed: Result<u64, u8>) {
    use cma_conversation_service::managed_refresh::rules::refresh_settings_ready;
    let refused = refresh_settings_ready(Err::<u64, u8>(9));
    assert(!refused); // checks refresh_settings_ready_rule with managed_refresh_client::check_refresh_settings_ready in managed_refresh::refresh_requires_new_idle_work_and_valid_settings
    let success = refresh_settings_ready(Ok::<u64, u8>(19));
    assert(success);
    let accepted = refresh_settings_ready(observed);
    assert(accepted ==> observed is Ok);
}

pub fn check_refresh_guard(
    activity: cma_conversation_service::managed_refresh::rules::RefreshGuardActivity,
    expected: cma_conversation_service::settings_replay::rules::RuntimeBinding<'_>,
    observed: Option<cma_conversation_service::settings_replay::rules::RuntimeBinding<'_>>,
    owner: &str,
    parent_owner: &str,
    parent_status: SandboxStatus,
    checkpoint: Option<&u64>,
) {
    use cma_conversation_service::managed_refresh::rules::{refresh_guard, RefreshGuardActivity};
    use cma_conversation_service::settings_replay::rules::RuntimeBinding;

    let original = RuntimeBinding { agent: "a", conversation: "c", generation: 4 };
    let changed = RuntimeBinding { generation: 5, ..original };
    let current = RefreshGuardActivity::Replay { current: true };
    let retargeted = refresh_guard(current, original, Some(changed), "o", "o", SandboxStatus::Active, None::<&u64>);
    assert(!retargeted); // checks refresh_guard_rule with managed_refresh_client::check_refresh_guard in managed_refresh::refresh_guard_preserves_custody
    let same = refresh_guard(current, original, Some(original), "o", "o", SandboxStatus::Active, None::<&u64>);
    assert(same);

    let checked = refresh_guard(activity, expected, observed, owner, parent_owner, parent_status, checkpoint);
    if checked {
        assert(owner@ == parent_owner@ && parent_status is Active && checkpoint is None);
        assert(observed is Some);
        let ghost seen = observed->Some_0;
        assert(expected.agent@ == seen.agent@ && expected.conversation@ == seen.conversation@ && expected.generation == seen.generation);
        match activity {
            RefreshGuardActivity::Replay { current } => assert(current),
            RefreshGuardActivity::Dispatch { idle, sequence, operation } => {
                assert(idle);
                assert(operation == Some((sequence, AgentOperationDelivery::DispatchFenced, true)));
            }
        }
    }
}

}
