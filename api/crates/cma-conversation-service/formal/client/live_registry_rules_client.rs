use cma_conversation_service::live_registry_rules::{
    registry_one_finished, registry_one_publication_read, registry_owner_ready,
    registry_owner_ready_rule, registry_published_current, registry_published_current_rule,
    registry_resolve_identity, registry_resolve_identity_rule, registry_one_current,
    registry_one_target_read, registry_prune_locks, registry_keep_lock,
    registry_target_available, registry_target_available_rule, RegistryLookup,
    registry_rollback_staged, registry_fence_generation, registry_one_watermark,
    registry_fence_generation_rule, registry_settings_read, registry_settings_wait,
    registry_runtime_fence, RegistrySettingsRead, RegistryStageOwner, registry_stage_owner,
    registry_related_owner, registry_one_related_owner, registry_related_owner_rule, registry_next_nonce,
    registry_open_writer,
};
use cma_conversation_service::live_recovery_selection::{AttachmentIdentity, StagingOwner};
use cma_conversation_service::ownership::OwnerStamp;
use cma_sandbox_domain::agent_operation_error::AgentRuntimeError;
use vstd::prelude::*;

verus! {

pub fn check_registry_owner_ready() {
    let expected = ("agent-a", "member-a", 29, 1);
    let changed_protocol = ("agent-a", "member-a", 29, 2);
    let finished = || -> (answer: bool) ensures answer { true };
    let running = || -> (answer: bool) ensures !answer { false };
    let wrong_generation = registry_owner_ready(8, 7, Some(expected), Some(expected), finished);
    let wrong_owner = registry_owner_ready(8, 8, Some(expected), Some(changed_protocol), running);
    let unscoped = registry_owner_ready(8, 8, None, None, finished);
    let exact = registry_owner_ready(8, 8, Some(expected), Some(expected), running);
    let stopped = registry_owner_ready(8, 8, Some(expected), Some(expected), finished);
    assert(!wrong_generation && !wrong_owner && unscoped && exact && !stopped); // checks registry_owner_ready_rule with check_registry_owner_ready in live_registry_rules::checks_the_exact_owner_without_reading_a_wrong_generation
}

pub fn check_registry_published_current() {
    let live = || -> (answer: bool) ensures answer { true };
    let closed = || -> (answer: bool) ensures !answer { false };
    let unpublished = registry_published_current(false, live, live);
    let closed_writer = registry_published_current(true, closed, live);
    let stale_owner = registry_published_current(true, live, closed);
    let ready = registry_published_current(true, live, live);
    assert(!unpublished && !closed_writer && !stale_owner && ready); // checks registry_published_current_rule with check_registry_published_current in live_registry_rules::checks_publication_then_writer_then_owner
}

proof fn owner_gate_has_one_result<Finished: FnOnce() -> bool>(
    expected_generation: u64, generation: u64, expected_owner: Option<OwnerStamp>,
    owner: Option<OwnerStamp>, finished: Finished, a: bool, b: bool,
)
    requires
        registry_one_finished(expected_generation, generation, expected_owner, owner, finished),
        registry_owner_ready_rule(expected_generation, generation, expected_owner, owner, finished, a),
        registry_owner_ready_rule(expected_generation, generation, expected_owner, owner, finished, b),
    ensures
        a == b,
{}

proof fn publication_has_one_result<Writer: FnOnce() -> bool, Owner: FnOnce() -> bool>(
    published: bool, writer: Writer, owner: Owner, a: bool, b: bool,
)
    requires
        registry_one_publication_read(published, writer, owner),
        registry_published_current_rule(published, writer, owner, a),
        registry_published_current_rule(published, writer, owner, b),
    ensures
        a == b,
{}

pub fn check_registry_resolve_identity() {
    let current = || -> (answer: bool) ensures answer { true };
    let stale = || -> (answer: bool) ensures !answer { false };
    let wrong = registry_resolve_identity("conv-a", "conv-b", true, stale);
    let pending = registry_resolve_identity("conv-a", "conv-a", false, stale);
    let stale = registry_resolve_identity("conv-a", "conv-a", true, stale);
    let ready = registry_resolve_identity("conv-a", "conv-a", true, current);
    assert(wrong == RegistryLookup::MissingConnection && pending == wrong && stale == RegistryLookup::StaleManager && ready == RegistryLookup::Ready); // checks registry_resolve_identity_rule with check_registry_resolve_identity in live_registry_rules::checks_identity_before_manager_currency
}

proof fn connection_has_one_result<Owner: FnOnce() -> bool>(
    expected: &str, retained: &str, published: bool, owner: Owner,
    a: RegistryLookup, b: RegistryLookup,
)
    requires
        registry_one_current(expected, retained, published, owner),
        registry_resolve_identity_rule(expected, retained, published, owner, a),
        registry_resolve_identity_rule(expected, retained, published, owner, b),
    ensures
        a == b,
{
    if !published || expected@ != retained@ {
        assert(a == RegistryLookup::MissingConnection);
        assert(b == RegistryLookup::MissingConnection);
    } else {
        assert(owner.ensures((), true) != owner.ensures((), false));
        if owner.ensures((), true) {
            assert(a == RegistryLookup::Ready);
            assert(b == RegistryLookup::Ready);
        } else {
            assert(a == RegistryLookup::StaleManager);
            assert(b == RegistryLookup::StaleManager);
        }
    }
}

pub fn check_registry_target_available() {
    let target = ("conv-a", 4);
    let live = || -> (answer: bool) ensures answer { true };
    let closed = || -> (answer: bool) ensures !answer { false };
    let wrong_generation = registry_target_available(target, ("conv-a", 5), true, live, live);
    let wrong_conversation = registry_target_available(target, ("conv-b", 4), true, live, live);
    let closed_writer = registry_target_available(target, target, true, closed, live);
    let ready = registry_target_available(target, target, true, live, live);
    assert(!wrong_generation && !wrong_conversation && !closed_writer && ready); // checks registry_target_available_rule with check_registry_target_available in live_registry_rules::checks_writer_before_exact_target_and_owner
}

proof fn target_has_one_result<Writer: FnOnce() -> bool, Owner: FnOnce() -> bool>(
    expected: (&str, u64), retained: (&str, u64), published: bool, writer: Writer, owner: Owner,
    a: bool, b: bool,
)
    requires
        registry_one_target_read(expected, retained, published, writer, owner),
        registry_target_available_rule(expected, retained, published, writer, owner, a),
        registry_target_available_rule(expected, retained, published, writer, owner, b),
    ensures a == b,
{}

pub fn check_registry_prune_locks() {
    let below = registry_prune_locks(63);
    let threshold = registry_prune_locks(64);
    assert(!below && threshold); // checks registry_prune_locks_rule with check_registry_prune_locks in live_registry_rules::starts_lock_pruning_at_sixty_four
}

pub fn check_registry_keep_lock() {
    let stale = registry_keep_lock(0);
    let live = registry_keep_lock(1);
    assert(!stale && live); // checks registry_keep_lock_rule with check_registry_keep_lock in live_registry_rules::keeps_only_locks_with_strong_references
}

pub fn check_registry_rollback_staged() {
    let attachment = AttachmentIdentity { conversation: "conv-a", generation: 6, fence: 13, nonce: 3 };
    let successor = AttachmentIdentity { conversation: "conv-a", generation: 6, fence: 13, nonce: 4 };
    let expected = registry_rollback_staged(true, attachment, Some(attachment));
    let wrong_nonce = registry_rollback_staged(true, attachment, Some(successor));
    let reused = registry_rollback_staged(false, attachment, Some(attachment));
    let absent = registry_rollback_staged(true, attachment, None);
    assert(expected && !wrong_nonce && !reused && !absent); // checks registry_rollback_staged_rule with check_registry_rollback_staged in live_registry_rules::only_removes_the_original_inserted_staged_attachment
}

pub fn check_registry_fence_generation() {
    let watermark = || -> (result: Option<u64>) ensures result == Some(13u64) { Some(13) };
    let missing = || -> (result: Option<u64>) ensures result is None { None };
    proof {
        assert(watermark.ensures((), Some(13u64)));
        assert forall |other: Option<u64>| watermark.ensures((), other) implies other == Some(13u64) by {}
        assert(missing.ensures((), None));
        assert forall |other: Option<u64>| missing.ensures((), other) implies other is None by {}
    }
    let explicit = registry_fence_generation(Some(9), watermark);
    let retained = registry_fence_generation(None, watermark);
    let absent = registry_fence_generation(None, missing);
    assert(explicit == 9 && retained == 13 && absent == 0); // checks registry_fence_generation_rule with check_registry_fence_generation in live_registry_rules::preserves_explicit_fence_generation_and_watermark_fallback
}

proof fn generation_has_one_result<Read: FnOnce() -> Option<u64>>(
    requested: Option<u64>, read: Read, a: u64, b: u64,
)
    requires
        registry_one_watermark(requested, read),
        registry_fence_generation_rule(requested, read, a),
        registry_fence_generation_rule(requested, read, b),
    ensures a == b,
{
    if requested is None && a != b {
        let selected = choose |selected: Option<u64>| read.ensures((), selected) && (
            forall |other: Option<u64>| read.ensures((), other) ==> other == selected
        );
        if read.ensures((), Some(a)) {
            assert(selected == Some(a));
        } else {
            assert(selected is None && a == 0);
        }
        if read.ensures((), Some(b)) {
            assert(selected == Some(b));
        } else {
            assert(selected is None && b == 0);
        }
    }
}

pub fn check_registry_settings_read(port: u64, detail: String) {
    let ghost original_detail = detail@;
    let ready = registry_settings_read(Ok(port));
    let unavailable = registry_settings_read::<u64>(Err(AgentRuntimeError::Unavailable(detail)));
    let stale = registry_settings_read::<u64>(Err(AgentRuntimeError::StaleGeneration));
    let missing = registry_settings_read::<u64>(Err(AgentRuntimeError::NotFound));
    assert(ready == RegistrySettingsRead::Return(Ok(port)) && (unavailable matches RegistrySettingsRead::Return(Err(AgentRuntimeError::Unavailable(retained))) && retained@ == original_detail) && stale == RegistrySettingsRead::Return(Err(AgentRuntimeError::StaleGeneration)) && missing is Recover); // checks registry_settings_read_rule with check_registry_settings_read in live_registry_rules::settings_retries_only_missing_connection
}

pub fn check_registry_settings_wait() {
    let ready = registry_settings_wait::<u32>(Ok(()));
    let elapsed = registry_settings_wait(Err(42u32));
    assert(ready is Ok && elapsed == Err(AgentRuntimeError::NotFound)); // checks registry_settings_wait_rule with check_registry_settings_wait in live_registry_rules::settings_timeout_keeps_missing_connection
}

pub fn check_registry_runtime_fence() {
    let absent = registry_runtime_fence(0);
    let first = registry_runtime_fence(1);
    assert(!absent && first); // checks registry_runtime_fence_rule with check_registry_runtime_fence in live_registry_rules::rejects_the_zero_fence_only
}

pub fn check_registry_stage_owner(old: u64, new: u64) {
    let local = registry_stage_owner::<u64>(None, None);
    let adopted = registry_stage_owner(None, Some((new, true)));
    let unavailable = registry_stage_owner(Some(old), None);
    let stale = registry_stage_owner(Some(old), Some((new, false)));
    let pair = registry_stage_owner(Some(old), Some((new, true)));
    assert(local is Local && adopted is Adopting && unavailable is Unavailable && stale is Unavailable && pair == (RegistryStageOwner::Compare { retained: old, requested: new })); // checks registry_stage_owner_rule with check_registry_stage_owner in live_registry_rules::staging_compares_only_with_the_current_owner
}

pub fn check_registry_related_owner() {
    let owner = ("agent-a", "member-a", 17, 1);
    let live = || -> (answer: bool) ensures answer { true };
    let aged = || -> (answer: bool) ensures !answer { false };
    let same = registry_related_owner(true, true, owner, owner, live, aged);
    let replacement = registry_related_owner(true, false, owner, owner, live, aged);
    let current = registry_related_owner(false, true, owner, owner, live, live);
    let former = registry_related_owner(false, true, owner, owner, live, aged);
    assert(same == (StagingOwner::Same { task_finished: Some(true) }) && replacement == (StagingOwner::Same { task_finished: None }) && current == (StagingOwner::Different { former_current: true, same_token: false }) && former == (StagingOwner::Different { former_current: false, same_token: true })); // checks registry_related_owner_rule with check_registry_related_owner in live_registry_rules::staging_consults_only_the_reached_task_or_former_owner
}

proof fn related_owner_has_one_result<Finished: FnOnce() -> bool, Current: FnOnce() -> bool>(
    same: bool, reuse: bool, old: OwnerStamp, new: OwnerStamp,
    finished: Finished, current: Current, a: StagingOwner, b: StagingOwner,
)
    requires
        registry_one_related_owner(same, reuse, finished, current),
        registry_related_owner_rule(same, reuse, old, new, finished, current, a),
        registry_related_owner_rule(same, reuse, old, new, finished, current, b),
    ensures a == b,
{}

pub fn check_registry_next_nonce() {
    let first = registry_next_nonce(0);
    let last = registry_next_nonce(u64::MAX - 1);
    let overflow = registry_next_nonce(u64::MAX);
    assert(first == Some(1u64) && last == Some(u64::MAX) && overflow is None); // checks registry_next_nonce_rule with check_registry_next_nonce in live_registry_rules::registry_nonce_keeps_the_exact_successor_or_overflow
}

pub fn check_registry_open_writer() {
    let writer = 71u64;
    let open = registry_open_writer(false, &writer);
    let closed = registry_open_writer(true, &writer);
    assert(open == Some(&71u64) && closed is None); // checks registry_open_writer_rule with check_registry_open_writer in live_registry_rules::gives_only_the_original_open_writer
}

}
