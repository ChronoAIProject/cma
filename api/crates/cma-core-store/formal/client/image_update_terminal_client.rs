use cma_core_store::rules::lower_hex_rule;
use cma_core_store::sandbox_transactions::image_update_recovery_rules::one_comparison;
use cma_core_store::sandbox_transactions::image_update_terminal_rules::{
    active_runtime_admitted, end_generation_settled, ended_phase, first_failure, later_time, paused_runtime_admitted, reported_image,
    request_fails, resumed_pause, update_end, update_end_follows, update_end_follows_rule, update_failure, used_dispatch, used_dispatch_rule, EndRow, EndedRequest,
    EndedRuntime, RetainedImage, UpdateEnd, UpdateFailure, UsedReceiver,
};
use cma_operation_runner::fenced_timeout::RollbackCause;
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::OpExecPhase;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub fn only_the_next_revision_ends_an_update<H, S: Copy + FnOnce(&H, &H) -> bool>(
        receipt: &[u8], torn: &[u8], sandbox: &str, owner: &str, other: &str, kept: &H, moved: &H, same: S,
    )
        requires
            lower_hex_rule(receipt@, true), lower_hex_rule(torn@, false), other@ != sandbox@, other@ != owner@,
            same.requires((kept, kept)), one_comparison(same, kept, kept), same.ensures((kept, kept), true),
            same.requires((moved, kept)), one_comparison(same, moved, kept), same.ensures((moved, kept), false),
    {
        let current = EndRow { id: sandbox, owner, home: kept, revision: 4 };
        let last = EndRow { id: sandbox, owner, home: kept, revision: u64::MAX };
        let first = EndRow { id: sandbox, owner, home: kept, revision: 0 };
        let next = EndRow { id: sandbox, owner, home: kept, revision: 5 };
        let own = update_end_follows(receipt, &current, &next, same);
        let unsealed = update_end_follows(torn, &current, &next, same);
        let repeated = update_end_follows(receipt, &current, &current, same);
        let foreign = update_end_follows(receipt, &current, &EndRow { id: other, owner, home: kept, revision: 5 }, same);
        let given = update_end_follows(receipt, &current, &EndRow { id: sandbox, owner: other, home: kept, revision: 5 }, same);
        let rehomed = update_end_follows(receipt, &current, &EndRow { id: sandbox, owner, home: moved, revision: 5 }, same);
        let wrapped = update_end_follows(receipt, &last, &first, same);
        assert(own && !unsealed && !repeated && !foreign && !given && !rehomed && !wrapped); // checks update_end_follows_rule with image_update_terminal_client::only_the_next_revision_ends_an_update in image_update_terminal::only_the_next_revision_ends_an_update
    }

    pub fn each_end_has_its_own_status() {
        let finished = update_end(None::<u8>, SandboxStatus::Active);
        let unfinished = update_end(None::<u8>, SandboxStatus::Paused);
        let restored = update_end(Some(3u8), SandboxStatus::Active);
        let paused = update_end(Some(3u8), SandboxStatus::Paused);
        let failed = update_end(Some(3u8), SandboxStatus::Failed);
        let rotating = update_end(None::<u8>, SandboxStatus::Rotating);
        assert(finished == Some(UpdateEnd::<u8>::Target) && restored == Some(UpdateEnd::Original(3u8)) && paused == Some(UpdateEnd::Paused(3u8)) && unfinished is None && failed is None && rotating is None); // checks update_end_rule with image_update_terminal_client::each_end_has_its_own_status in image_update_terminal::each_end_publishes_its_own_runtime
    }

    pub fn only_the_stored_batch_ends_its_leg<D, S: Copy + FnOnce(&D, &D) -> bool>(own: D, foreign: D, unsent: D, sent: &D, same: S)
        requires
            same.requires((&own, sent)), one_comparison(same, &own, sent), same.ensures((&own, sent), true),
            same.requires((&foreign, sent)), one_comparison(same, &foreign, sent), same.ensures((&foreign, sent), false),
    {
        let ghost stored = own;
        let own = used_dispatch(Some(own), Some(sent), same);
        let foreign = used_dispatch(Some(foreign), Some(sent), same);
        let unsent = used_dispatch(Some(unsent), None, same);
        let unstored = used_dispatch(None, Some(sent), same);
        assert(own == Some(stored) && foreign is None && unsent is None && unstored is None); // checks used_dispatch_rule with image_update_terminal_client::only_the_stored_batch_ends_its_leg in image_update_terminal::only_the_stored_batch_ends_its_leg
    }

    pub fn an_active_end_runs_at_its_receiver(id: &str, image: &str, boot: &str, other: &str)
        requires other@ != id@, other@ != image@, other@ != boot@,
    {
        let receiver = UsedReceiver { runtime_id: id, generation: 7, boot_id: boot };
        let late = UsedReceiver { runtime_id: id, generation: 8, boot_id: boot };
        let own = active_runtime_admitted(Some(EndedRuntime { id, image, generation: Some(7), boot: Some(boot) }), image, 7, &receiver);
        let stopped = active_runtime_admitted(None, image, 7, &receiver);
        let replaced = active_runtime_admitted(Some(EndedRuntime { id: other, image, generation: Some(7), boot: Some(boot) }), image, 7, &receiver);
        let wrong = active_runtime_admitted(Some(EndedRuntime { id, image: other, generation: Some(7), boot: Some(boot) }), image, 7, &receiver);
        let uncounted = active_runtime_admitted(Some(EndedRuntime { id, image, generation: None, boot: Some(boot) }), image, 7, &receiver);
        let unbooted = active_runtime_admitted(Some(EndedRuntime { id, image, generation: Some(7), boot: None }), image, 7, &receiver);
        let rebooted = active_runtime_admitted(Some(EndedRuntime { id, image, generation: Some(7), boot: Some(other) }), image, 7, &receiver);
        let received = active_runtime_admitted(Some(EndedRuntime { id, image, generation: Some(7), boot: Some(boot) }), image, 7, &late);
        assert(own && !stopped && !replaced && !wrong && !uncounted && !unbooted && !rebooted && !received); // checks active_runtime_rule with image_update_terminal_client::an_active_end_runs_at_its_receiver in image_update_terminal::an_active_end_runs_at_its_receiver
    }

    pub fn a_paused_end_keeps_the_original(id: &str, image: &str, other: &str)
        requires other@ != id@, other@ != image@,
    {
        let original = RetainedImage { id, image };
        let own = paused_runtime_admitted(None::<u8>, None::<u8>, Some(RetainedImage { id, image }), &original);
        let sent = paused_runtime_admitted(Some(1u8), None::<u8>, Some(RetainedImage { id, image }), &original);
        let running = paused_runtime_admitted(None::<u8>, Some(1u8), Some(RetainedImage { id, image }), &original);
        let lost = paused_runtime_admitted(None::<u8>, None::<u8>, None, &original);
        let replaced = paused_runtime_admitted(None::<u8>, None::<u8>, Some(RetainedImage { id: other, image }), &original);
        let changed = paused_runtime_admitted(None::<u8>, None::<u8>, Some(RetainedImage { id, image: other }), &original);
        assert(own && !sent && !running && !lost && !replaced && !changed); // checks paused_runtime_rule with image_update_terminal_client::a_paused_end_keeps_the_original in image_update_terminal::a_paused_end_keeps_the_original
    }

    pub fn an_end_leaves_no_update_behind() {
        let own = end_generation_settled(7, 7, None::<u8>);
        let early = end_generation_settled(6, 7, None::<u8>);
        let late = end_generation_settled(8, 7, None::<u8>);
        let pending = end_generation_settled(7, 7, Some(1u8));
        assert(own && !early && !late && !pending); // checks end_generation_rule with image_update_terminal_client::an_end_leaves_no_update_behind in image_update_terminal::an_end_leaves_no_update_behind
    }

    pub fn only_the_open_request_of_the_target_fails(target: &str, other: &str)
        requires other@ != target@,
    {
        let open = request_fails(target, Some(EndedRequest { target, started: Some(1u8), completed: None, failed: None }));
        let absent = request_fails(target, None::<EndedRequest<'_, u8>>);
        let foreign = request_fails(target, Some(EndedRequest { target: other, started: Some(1u8), completed: None, failed: None }));
        let waiting = request_fails(target, Some(EndedRequest { target, started: None::<u8>, completed: None, failed: None }));
        let completed = request_fails(target, Some(EndedRequest { target, started: Some(1u8), completed: Some(2u8), failed: None }));
        let failed = request_fails(target, Some(EndedRequest { target, started: Some(1u8), completed: None, failed: Some(2u8) }));
        assert(open && !absent && !foreign && !waiting && !completed && !failed); // checks request_fails_rule with image_update_terminal_client::only_the_open_request_of_the_target_fails in image_update_terminal::only_the_open_request_of_the_target_fails
    }

    pub fn only_a_passed_deadline_reads_as_a_timeout() {
        let late = update_failure(RollbackCause::Deadline);
        let refused = update_failure(RollbackCause::EffectRefused);
        let expired = update_failure(RollbackCause::CreateCredentialExpiry);
        assert(late is TimedOut && refused is Refused && expired is Refused); // checks update_failure_rule with image_update_terminal_client::only_a_passed_deadline_reads_as_a_timeout in image_update_terminal::only_a_passed_deadline_reads_as_a_timeout
    }

    pub fn the_first_failure_stays() {
        let kept = first_failure(Some(4u8), 9u8);
        let own = first_failure(None, 9u8);
        assert(kept == 4 && own == 9); // checks first_failure_rule with image_update_terminal_client::the_first_failure_stays in image_update_terminal::a_parked_update_keeps_its_first_failure
    }

    pub fn a_parked_update_records_the_later_time(now: &str, same: &str, before: &str, ahead: &str, finer: &str)
        requires
            now.spec_bytes() == seq![50u8, 48u8], same.spec_bytes() == seq![50u8, 48u8], before.spec_bytes() == seq![49u8, 57u8],
            ahead.spec_bytes() == seq![50u8, 49u8], finer.spec_bytes() == seq![50u8, 48u8, 46u8], same@ == now@,
            before@ != now@, ahead@ != now@, finer@ != now@,
    {
        let advanced = later_time(now, before);
        let repeated = later_time(now, same);
        let regressed = later_time(now, ahead);
        let longer = later_time(now, finer);
        proof {
            assert(now.spec_bytes()[1] < ahead.spec_bytes()[1]);
            assert(finer.spec_bytes()[2] == 46u8);
        }
        assert(advanced@ == now@ && repeated@ == now@ && regressed@ == ahead@ && longer@ == finer@); // checks later_time_rule with image_update_terminal_client::a_parked_update_records_the_later_time in image_update_terminal::a_parked_update_records_the_later_time
    }

    pub fn only_a_finished_update_reports_its_image(image: &str, empty: &str)
        requires image@.len() > 0, empty@.len() == 0,
    {
        let finished = reported_image(SandboxStatus::Rotating, SandboxStatus::Active, Some(image), false);
        let unnamed = reported_image(SandboxStatus::Rotating, SandboxStatus::Active, Some(empty), false);
        let stopped = reported_image(SandboxStatus::Rotating, SandboxStatus::Active, None, false);
        let restored = reported_image(SandboxStatus::Rotating, SandboxStatus::Active, Some(image), true);
        let paused = reported_image(SandboxStatus::Rotating, SandboxStatus::Paused, None, false);
        let repeated = reported_image(SandboxStatus::Active, SandboxStatus::Active, Some(image), false);
        assert(finished matches Ok(Some(named)) && named@ == image@ && unnamed is Err && stopped is Err && restored == Ok::<Option<&str>, _>(None) && paused == Ok::<Option<&str>, _>(None) && repeated == Ok::<Option<&str>, _>(None)); // checks reported_image_rule with image_update_terminal_client::only_a_finished_update_reports_its_image in image_update_terminal::emits_target_bound_rotated_event_only_on_non_rollback_activation
    }

    pub fn a_replay_names_the_ended_phase() {
        let finished = ended_phase(false);
        let returned = ended_phase(true);
        assert(finished is Executing && returned is FencingRollback); // checks ended_phase_rule with image_update_terminal_client::a_replay_names_the_ended_phase in image_update_terminal::a_replay_names_every_field_of_its_end
    }

    pub fn a_receipt_names_the_interrupted_pause() {
        let resumed = resumed_pause(Some(1u8), Some(2u16));
        let unsent = resumed_pause(None::<u8>, Some(2u16));
        let undisturbed = resumed_pause(Some(1u8), None::<u16>);
        assert(resumed == Some((1u8, 2u16)) && unsent is None && undisturbed is None); // checks resumed_pause_rule with image_update_terminal_client::a_receipt_names_the_interrupted_pause in image_update_terminal::a_receipt_names_the_interrupted_pause
    }

    /// The same inputs have one answer.
    proof fn update_end_follows_has_one_answer<H, Call3: FnOnce(&H, &H) -> bool>(
        receipt: &[u8], current: &EndRow<'_, H>, next: &EndRow<'_, H>, same_home: Call3, one: bool, other: bool,
    )
        requires
            lower_hex_rule(receipt@, true) && next.id@ == current.id@ && next.owner@ == current.owner@
            ==> same_home.requires((next.home, current.home)) && one_comparison(same_home, next.home, current.home),
            update_end_follows_rule(receipt@, current, next, same_home, one),
            update_end_follows_rule(receipt@, current, next, same_home, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn used_dispatch_has_one_answer<D, Call2: FnOnce(&D, &D) -> bool>(
        stored: Option<D>, used: Option<&D>, same: Call2, one: Option<D>, other: Option<D>,
    )
        requires
            (stored, used) matches (Some(stored), Some(used))
            ==> same.requires((&stored, used)) && one_comparison(same, &stored, used),
            used_dispatch_rule(stored, used, same, one),
            used_dispatch_rule(stored, used, same, other),
        ensures
            one == other,
    {
    }
}
