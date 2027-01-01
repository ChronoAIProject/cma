use cma_core_store::retained_revive_agents::rules::PausedAgentLineage;
use cma_core_store::sandbox_transactions::image_update_batch_rules::{
    anchor_follows_target, batch_receiver_admitted, batch_slot, record_step, leg_open, leg_terms, one_comparison, one_late, one_result_of, participant_admitted,
    source_deadline, source_unlaunched, updates_image, AllowedReceiver, BatchReceiver, RecordStep, LegTerms,
};
use cma_core_store::sandbox_transactions::image_update_batch_rules::rollback_field;
use cma_core_store::sandbox_transactions::recovery_pause_rules::{answered, one_answer};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::OpExecPhase;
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

    pub fn a_rollback_uses_its_reserved_terms<E, R: FnOnce() -> Result<Option<LegTerms>, E>>(operation: LegTerms, reserved: R, Ghost(terms): Ghost<Result<Option<LegTerms>, E>>)
        requires reserved.requires(()), one_late(reserved), reserved.ensures((), terms),
    {
        let unread = || -> (terms: Result<Option<LegTerms>, E>) requires false, { Ok(None) };
        let forward = leg_terms(OpExecPhase::Executing, operation, unread);
        let back = leg_terms(OpExecPhase::FencingRollback, operation, reserved);
        assert(forward == Ok::<Option<LegTerms>, E>(Some(operation)) && back == terms); // checks leg_terms_rule with image_update_batch_client::a_rollback_uses_its_reserved_terms in image_update_batch::a_rollback_uses_its_reserved_terms
    }

    pub fn a_batch_goes_only_to_the_new_boot<B: Copy + FnOnce(&str) -> bool, H: Copy + FnOnce(&str) -> bool>(
        boot: &str, old: &str, loose: &str, payload: &str, partial: &str, exact_boot: B, exact_payload: H,
    )
        requires
            boot@ != old@, loose@ != old@, boot@ != "runtime"@, boot@ != "home"@,
            exact_boot.requires((boot,)), one_result_of(exact_boot, boot), exact_boot.ensures((boot,), true),
            exact_boot.requires((loose,)), one_result_of(exact_boot, loose), exact_boot.ensures((loose,), false),
            exact_payload.requires((payload,)), one_result_of(exact_payload, payload), exact_payload.ensures((payload,), true),
            exact_payload.requires((partial,)), one_result_of(exact_payload, partial), exact_payload.ensures((partial,), false),
    {
        let sent = BatchReceiver { runtime_id: "runtime", sandbox_id: "sandbox", generation: 7, boot_id: boot, home_identity: "home", payload_sha256: payload };
        let unformed = BatchReceiver { runtime_id: "runtime", sandbox_id: "sandbox", generation: 7, boot_id: loose, home_identity: "home", payload_sha256: payload };
        let cut = BatchReceiver { runtime_id: "runtime", sandbox_id: "sandbox", generation: 7, boot_id: boot, home_identity: "home", payload_sha256: partial };
        let row = AllowedReceiver { runtime_id: "runtime", sandbox_id: "sandbox", generation: 7, original_boot: Some(old), home_identity: "home" };
        let same = AllowedReceiver { runtime_id: "runtime", sandbox_id: "sandbox", generation: 7, original_boot: Some(boot), home_identity: "home" };
        let next = AllowedReceiver { runtime_id: "runtime", sandbox_id: "sandbox", generation: 8, original_boot: None, home_identity: "home" };
        let moved = AllowedReceiver { runtime_id: "runtime", sandbox_id: "sandbox", generation: 7, original_boot: None, home_identity: boot };
        let exact = batch_receiver_admitted(&sent, &row, exact_boot, exact_payload);
        let reused = batch_receiver_admitted(&sent, &same, exact_boot, exact_payload);
        let later = batch_receiver_admitted(&sent, &next, exact_boot, exact_payload);
        let away = batch_receiver_admitted(&sent, &moved, exact_boot, exact_payload);
        let form = batch_receiver_admitted(&unformed, &row, exact_boot, exact_payload);
        let part = batch_receiver_admitted(&cut, &row, exact_boot, exact_payload);
        assert(exact && !reused && !later && !away && !form && !part); // checks batch_receiver_rule with image_update_batch_client::a_batch_goes_only_to_the_new_boot in image_update_batch::a_batch_goes_only_to_the_new_boot
    }

    pub fn a_rollback_never_reuses_the_boot_of_the_target<B, E, T: FnOnce() -> Result<Option<B>, E>, J: FnOnce(&B) -> Result<(), E>, S: FnOnce(&B) -> bool>(
        target: T, judge: J, same_boot: S, Ghost(row): Ghost<Result<Option<B>, E>>, Ghost(valid): Ghost<Result<(), E>>, Ghost(reused): Ghost<bool>,
    )
        requires
            target.requires(()), one_late(target), target.ensures((), row),
            forall|batch: &B| #[trigger] judge.requires((batch,)), forall|batch: &B| #[trigger] one_result_of(judge, batch),
            forall|batch: &B| #[trigger] same_boot.requires((batch,)), forall|batch: &B| #[trigger] one_result_of(same_boot, batch),
            row matches Ok(Some(batch)) ==> judge.ensures((&batch,), valid) && same_boot.ensures((&batch,), reused),
    {
        let unread = || -> (row: Result<Option<B>, E>) requires false, { Ok(None) };
        let unjudged = |batch: &B| -> (valid: Result<(), E>) requires false, { Ok(()) };
        let uncompared = |batch: &B| -> (same: bool) requires false, { true };
        let forward = anchor_follows_target(OpExecPhase::Executing, unread, unjudged, uncompared);
        let back = anchor_follows_target(OpExecPhase::FencingRollback, target, judge, same_boot);
        proof {
            match row { Ok(Some(batch)) => { assert(one_result_of(judge, &batch) && one_result_of(same_boot, &batch)); } _ => {} }
        }
        assert(forward == Ok::<bool, E>(true) && back == match row { Err(error) => Err(error), Ok(None) => Ok::<bool, E>(true), Ok(Some(_)) => match valid { Err(error) => Err(error), Ok(_) => Ok(!reused) } }); // checks anchor_follows_rule with image_update_batch_client::a_rollback_never_reuses_the_boot_of_the_target in image_update_batch::a_rollback_never_reuses_the_boot_of_the_target
    }

    pub fn another_batch_never_replaces_the_stored_one<B, S: Copy + FnOnce(&B, &B) -> bool>(stored: &B, again: &B, changed: &B, same: S)
        requires
            same.requires((stored, again)), one_comparison(same, stored, again), same.ensures((stored, again), true),
            same.requires((stored, changed)), one_comparison(same, stored, changed), same.ensures((stored, changed), false),
    {
        let unread = |a: &B, b: &B| -> (same: bool) requires false, { true };
        let first = record_step(None, again, unread);
        let repeated = record_step(Some(stored), again, same);
        let other = record_step(Some(stored), changed, same);
        assert(first is Record && repeated is Confirm && other is Supersede); // checks record_step_rule with image_update_batch_client::another_batch_never_replaces_the_stored_one in image_update_batch::another_batch_never_replaces_the_stored_one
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

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::image_update_batch_rules::*;

    /// The same inputs have one answer.
    proof fn leg_open_has_one_answer<Call1: Fn(&'static str) -> bool>(
        phase: OpExecPhase, stored: Call1, one: bool, other: bool,
    )
        requires
            forall|field: &'static str| stored.requires((field,)), one_answer(stored),
            leg_open_rule(phase, stored, one),
            leg_open_rule(phase, stored, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn leg_terms_has_one_answer<E, Call2: FnOnce() -> Result<Option<LegTerms>, E>>(
        phase: OpExecPhase, operation: LegTerms, reserved: Call2, one: Result<Option<LegTerms>, E>, other: Result<Option<LegTerms>, E>,
    )
        requires
            phase is FencingRollback ==> reserved.requires(()) && one_late(reserved),
            leg_terms_rule(phase, operation, reserved, one),
            leg_terms_rule(phase, operation, reserved, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn batch_receiver_admitted_has_one_answer<Call2: FnOnce(&str) -> bool, Call3: FnOnce(&str) -> bool>(
        receiver: &BatchReceiver<'_>, allowed: &AllowedReceiver<'_>, exact_boot: Call2, exact_payload: Call3, one: bool, other: bool,
    )
        requires
            exact_boot.requires((receiver.boot_id,)), one_result_of(exact_boot, receiver.boot_id),
            exact_payload.requires((receiver.payload_sha256,)), one_result_of(exact_payload, receiver.payload_sha256),
            batch_receiver_rule(receiver, allowed, exact_boot, exact_payload, one),
            batch_receiver_rule(receiver, allowed, exact_boot, exact_payload, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn anchor_follows_target_has_one_answer<B, E, Call1: FnOnce() -> Result<Option<B>, E>, Call2: FnOnce(&B) -> Result<(), E>, Call3: FnOnce(&B) -> bool>(
        phase: OpExecPhase, target: Call1, judge: Call2, same_boot: Call3, one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            phase is FencingRollback ==> target.requires(()) && one_late(target)
            && (forall|batch: &B| #[trigger] judge.requires((batch,))) && (forall|batch: &B| #[trigger] one_result_of(judge, batch))
            && (forall|batch: &B| #[trigger] same_boot.requires((batch,))) && (forall|batch: &B| #[trigger] one_result_of(same_boot, batch)),
            anchor_follows_rule(phase, target, judge, same_boot, one),
            anchor_follows_rule(phase, target, judge, same_boot, other),
        ensures
            one == other,
    {
        if phase is FencingRollback {
            let row = choose|row: Result<Option<B>, E>| #[trigger] target.ensures((), row);
            match row {
                Ok(Some(batch)) => {
                    assert(one_result_of(judge, &batch));
                    assert(one_result_of(same_boot, &batch));
                },
                _ => {},
            }
        }
    }

    /// The same inputs have one answer.
    proof fn record_step_has_one_answer<B, Call2: FnOnce(&B, &B) -> bool>(
        stored: Option<&B>, proposed: &B, same: Call2, one: RecordStep, other: RecordStep,
    )
        requires
            stored matches Some(stored) ==> same.requires((stored, proposed)) && one_comparison(same, stored, proposed),
            record_step_rule(stored, proposed, same, one),
            record_step_rule(stored, proposed, same, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn source_unlaunched_has_one_answer<L, Call2: Fn(&'static str) -> bool>(
        phase: OpExecPhase, reserved: Option<Option<&L>>, stored: Call2, one: bool, other: bool,
    )
        requires
            forall|field: &'static str| stored.requires((field,)), one_answer(stored),
            source_unlaunched_rule(phase, reserved, stored, one),
            source_unlaunched_rule(phase, reserved, stored, other),
        ensures
            one == other,
    {
    }
}
