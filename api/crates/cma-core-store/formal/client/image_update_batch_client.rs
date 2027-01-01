use cma_core_store::retained_revive_agents::rules::PausedAgentLineage;
use cma_core_store::sandbox_transactions::image_update_batch_rules::{
    anchor_follows_target, batch_receiver_admitted, batch_slot, record_step, leg_open, leg_terms, participant_admitted,
    source_deadline, source_unlaunched, updates_image, AllowedReceiver, BatchReceiver, RecordStep, LegTerms,
};
use cma_core_store::sandbox_transactions::image_update_batch_rules::rollback_field;
use cma_core_store::sandbox_transactions::recovery_pause_rules::{answered, one_answer};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::OpExecPhase;
use cma_core_store::sandbox_transactions::image_update_batch_rules::{anchor_follows_rule, batch_receiver_rule, leg_terms_rule, record_step_rule};
use vstd::prelude::*;

verus! {
    pub fn only_an_image_update_has_a_batch() {
        let update = updates_image(MajorOpKind::UpdateSandboxImage);
        let revive = updates_image(MajorOpKind::ReviveSandbox);
        let pause = updates_image(MajorOpKind::PauseSandbox);
        assert(update && !revive && !pause); // checks updates_image_rule with image_update_batch_client::only_an_image_update_has_a_batch in image_update_batch::another_operation_reads_no_batch
    }

    pub fn each_leg_keeps_its_own_batch() {
        let forward = batch_slot(OpExecPhase::Executing);
        let back = batch_slot(OpExecPhase::FencingRollback);
        assert(forward.field@ == "op_image_update_target_dispatch"@ && forward.launch is StartTarget && back.field@ == "op_image_update_anchor_dispatch"@ && back.launch is StartAnchor && forward.stored_deadline is None && back.stored_deadline is Some && back.stored_deadline->0@ == "$op_image_update_rollback.deadline_at_ms"@); // checks batch_slot_rule with image_update_batch_client::each_leg_keeps_its_own_batch in image_update_batch::each_leg_keeps_its_own_batch
    }

    /// The row is any one that either stores a field or does not.
    pub fn a_started_rollback_closes_the_forward_leg<F: Copy + Fn(&'static str) -> bool>(stored: F)
        requires one_answer(stored), forall|field: &'static str| stored.requires((field,)),
    {
        let open = leg_open(OpExecPhase::Executing, stored);
        let back = leg_open(OpExecPhase::FencingRollback, stored);
        let ghost started = exists|name: Seq<char>| #[trigger] rollback_field(name) && answered(stored, name, true);
        assert(back && (open <==> !started)); // checks leg_open_rule with image_update_batch_client::a_started_rollback_closes_the_forward_leg in image_update_batch::a_started_rollback_closes_the_forward_leg
    }

    pub fn a_rollback_uses_its_reserved_terms() {
        let operation = LegTerms { generation: 7, deadline_at_ms: 40 };
        let leg = LegTerms { generation: 8, deadline_at_ms: 90 };
        let reserved = || -> (terms: Result<Option<LegTerms>, u8>) ensures terms == Ok::<Option<LegTerms>, u8>(Some(leg)) { Ok(Some(leg)) };
        let missing = || -> (terms: Result<Option<LegTerms>, u8>) ensures terms == Ok::<Option<LegTerms>, u8>(None) { Ok(None) };
        let forward = leg_terms(OpExecPhase::Executing, operation, reserved);
        let back = leg_terms(OpExecPhase::FencingRollback, operation, reserved);
        let unreserved = leg_terms(OpExecPhase::FencingRollback, operation, missing);
        assert(forward == Ok::<Option<LegTerms>, u8>(Some(operation)) && back == Ok::<Option<LegTerms>, u8>(Some(leg)) && unreserved == Ok::<Option<LegTerms>, u8>(None)); // checks leg_terms_rule with image_update_batch_client::a_rollback_uses_its_reserved_terms in image_update_batch::a_rollback_uses_its_reserved_terms
    }

    pub fn a_batch_goes_only_to_the_new_boot(boot: &str, old: &str)
        requires boot@ != old@, boot@ != "runtime"@,
    {
        let yes = |text: &str| -> (yes: bool) ensures yes { true };
        let no = |text: &str| -> (yes: bool) ensures !yes { false };
        let sent = BatchReceiver { runtime_id: "runtime", sandbox_id: "sandbox", generation: 7, boot_id: boot, home_identity: "home", payload_sha256: "payload" };
        let row = AllowedReceiver { runtime_id: "runtime", sandbox_id: "sandbox", generation: 7, original_boot: Some(old), home_identity: "home" };
        let same = AllowedReceiver { runtime_id: "runtime", sandbox_id: "sandbox", generation: 7, original_boot: Some(boot), home_identity: "home" };
        let next = AllowedReceiver { runtime_id: "runtime", sandbox_id: "sandbox", generation: 8, original_boot: None, home_identity: "home" };
        let moved = AllowedReceiver { runtime_id: "runtime", sandbox_id: "sandbox", generation: 7, original_boot: None, home_identity: boot };
        let exact = batch_receiver_admitted(&sent, &row, yes, yes);
        let reused = batch_receiver_admitted(&sent, &same, yes, yes);
        let later = batch_receiver_admitted(&sent, &next, yes, yes);
        let form = batch_receiver_admitted(&sent, &row, no, yes);
        let payload = batch_receiver_admitted(&sent, &row, yes, no);
        assert(exact && !reused && !later && !form && !payload); // checks batch_receiver_rule with image_update_batch_client::a_batch_goes_only_to_the_new_boot in image_update_batch::a_batch_goes_only_to_the_new_boot
    }

    pub fn a_rollback_never_reuses_the_boot_of_the_target() {
        let stored = || -> (row: Result<Option<u64>, u8>) ensures row == Ok::<Option<u64>, u8>(Some(5)) { Ok(Some(5)) };
        let none = || -> (row: Result<Option<u64>, u8>) ensures row == Ok::<Option<u64>, u8>(None) { Ok(None) };
        let broken = || -> (row: Result<Option<u64>, u8>) ensures row == Err::<Option<u64>, u8>(3) { Err(3) };
        let valid = |batch: &u64| -> (valid: Result<(), u8>) ensures valid == Ok::<(), u8>(()) { Ok(()) };
        let foreign = |batch: &u64| -> (valid: Result<(), u8>) ensures valid == Err::<(), u8>(4) { Err(4) };
        let same = |batch: &u64| -> (same: bool) ensures same == (*batch == 5) { *batch == 5 };
        let other = |batch: &u64| -> (same: bool) ensures same == (*batch == 6) { *batch == 6 };
        let forward = anchor_follows_target(OpExecPhase::Executing, broken, foreign, same);
        let first = anchor_follows_target(OpExecPhase::FencingRollback, none, foreign, same);
        let new = anchor_follows_target(OpExecPhase::FencingRollback, stored, valid, other);
        let reused = anchor_follows_target(OpExecPhase::FencingRollback, stored, valid, same);
        let refused = anchor_follows_target(OpExecPhase::FencingRollback, stored, foreign, same);
        let unread = anchor_follows_target(OpExecPhase::FencingRollback, broken, valid, other);
        assert(forward == Ok::<bool, u8>(true) && first == Ok::<bool, u8>(true) && new == Ok::<bool, u8>(true) && reused == Ok::<bool, u8>(false) && refused == Err::<bool, u8>(4) && unread == Err::<bool, u8>(3)); // checks anchor_follows_rule with image_update_batch_client::a_rollback_never_reuses_the_boot_of_the_target in image_update_batch::a_rollback_never_reuses_the_boot_of_the_target
    }

    pub fn another_batch_never_replaces_the_stored_one() {
        let same = |a: &u64, b: &u64| -> (same: bool) ensures same == (*a == *b) { *a == *b };
        let first = record_step(None, &1, same);
        let again = record_step(Some(&1), &1, same);
        let other = record_step(Some(&1), &2, same);
        assert(first is Record && again is Confirm && other is Supersede); // checks record_step_rule with image_update_batch_client::another_batch_never_replaces_the_stored_one in image_update_batch::another_batch_never_replaces_the_stored_one
    }

    pub fn only_the_forward_leg_must_find_its_source_in_time() {
        let forward = source_deadline(OpExecPhase::Executing, 40);
        let back = source_deadline(OpExecPhase::FencingRollback, 40);
        assert(forward == Some(40i64) && back is None); // checks source_deadline_rule with image_update_batch_client::only_the_forward_leg_must_find_its_source_in_time in image_update_batch::only_the_forward_leg_must_find_its_source_in_time
    }

    /// The row is any one that either stores a field or does not.
    pub fn an_open_target_launch_hides_the_source<F: Copy + Fn(&'static str) -> bool>(launch: u64, stored: F)
        requires one_answer(stored), forall|field: &'static str| stored.requires((field,)),
    {
        let forward = source_unlaunched(OpExecPhase::Executing, None::<Option<&u64>>, stored);
        let closed = source_unlaunched(OpExecPhase::FencingRollback, Some(Some(&launch)), stored);
        let open = source_unlaunched(OpExecPhase::FencingRollback, Some(None::<&u64>), stored);
        let unreserved = source_unlaunched(OpExecPhase::FencingRollback, None::<Option<&u64>>, stored);
        let ghost started = answered(stored, "op_image_update_start_target"@, true) || answered(stored, "op_image_update_target_dispatch"@, true);
        assert(forward && closed && (open <==> !started) && (unreserved <==> !started)); // checks source_unlaunched_rule with image_update_batch_client::an_open_target_launch_hides_the_source in image_update_batch::an_open_target_launch_hides_the_source
    }

    pub fn only_a_settled_paused_agent_takes_part(sandbox_id: &str, owner: &str, other: &str)
        requires owner@ != other@,
    {
        let paused = PausedAgentLineage { sandbox_id, owner, status: "paused" };
        let foreign = PausedAgentLineage { sandbox_id, owner: other, status: "paused" };
        let settled = participant_admitted(&paused, None::<u8>, None::<u8>, sandbox_id, owner);
        let turning = participant_admitted(&paused, Some(1u8), None::<u8>, sandbox_id, owner);
        let timed = participant_admitted(&paused, None::<u8>, Some(1u8), sandbox_id, owner);
        let other = participant_admitted(&foreign, None::<u8>, None::<u8>, sandbox_id, owner);
        assert(settled && !turning && !timed && !other); // checks participant_rule with image_update_batch_client::only_a_settled_paused_agent_takes_part in image_update_batch::only_a_settled_paused_agent_takes_part
    }

    proof fn leg_terms_has_one_answer<E, F: FnOnce() -> Result<Option<LegTerms>, E>>(
        phase: OpExecPhase, operation: LegTerms, reserved: F,
        one: Result<Option<LegTerms>, E>, other: Result<Option<LegTerms>, E>,
    )
        requires
            cma_core_store::rules::answers_one_result(reserved),
            leg_terms_rule(phase, operation, reserved, one),
            leg_terms_rule(phase, operation, reserved, other),
        ensures
            one == other,
    {
    }

    proof fn batch_receiver_admitted_has_one_answer<B: FnOnce(&str) -> bool, D: FnOnce(&str) -> bool>(
        receiver: &BatchReceiver<'_>, allowed: &AllowedReceiver<'_>, exact_boot: B, exact_payload: D,
        one: bool, other: bool,
    )
        requires
            cma_core_store::rules::answers_one_result_to(exact_boot, receiver.boot_id),
            cma_core_store::rules::answers_one_result_to(exact_payload, receiver.payload_sha256),
            batch_receiver_rule(receiver, allowed, exact_boot, exact_payload, one),
            batch_receiver_rule(receiver, allowed, exact_boot, exact_payload, other),
        ensures
            one == other,
    {
    }

    proof fn anchor_follows_target_has_one_answer<B, E, T: FnOnce() -> Result<Option<B>, E>, J: FnOnce(&B) -> Result<(), E>, S: FnOnce(&B) -> bool>(
        phase: OpExecPhase, target: T, judge: J, same_boot: S,
        one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            cma_core_store::rules::answers_one_result(target),
            forall|batch: B| #[trigger] target.ensures((), Ok::<Option<B>, E>(Some(batch))) ==> cma_core_store::rules::answers_one_result_to(judge, &batch) && cma_core_store::rules::answers_one_result_to(same_boot, &batch),
            anchor_follows_rule(phase, target, judge, same_boot, one),
            anchor_follows_rule(phase, target, judge, same_boot, other),
        ensures
            one == other,
    {
    }

    proof fn record_step_has_one_answer<B, F: FnOnce(&B, &B) -> bool>(
        stored: Option<&B>, proposed: &B, same: F,
        one: RecordStep, other: RecordStep,
    )
        requires
            stored matches Some(held) ==> cma_core_store::rules::answers_one_result_for(same, held, proposed),
            record_step_rule(stored, proposed, same, one),
            record_step_rule(stored, proposed, same, other),
        ensures
            one == other,
    {
    }
}
