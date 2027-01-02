use cma_operation_runner::fenced_timeout::retire_sandbox_rules::{
    retirement_action, retirement_cursor, retirement_finality_action, retirement_home_fields,
    retirement_home_plan, retirement_home_write, retirement_home_commit, retirement_progress,
    retirement_home_cleanup_answers, retirement_home_write_result, retirement_home_commit_answers,
    retirement_home_commit_result, RetirementHomeWrite,
    retirement_publication_source, retirement_readback_matches, retirement_seal_action,
    retirement_sweep_gate, retirement_terminal_action, retirement_write, RetireSandboxTarget,
    RetirementAction, RetirementCleanupWrite, RetirementNativeHome, RetirementCursor, RetirementFence, RetirementFinality,
    RetirementFinalityAction, RetirementHomeCleanup, RetirementIdentity, RetirementObservation,
    RetirementPublication, RetirementPublicationSource, RetirementSealObservation,
    RetirementSealPrefix, RetirementSweepAction, RetirementSweepStage, RetirementTerminalStage,
};
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn retirement_preserves_discovered_authority<Sandbox, Owner>(
    sandbox: &Sandbox, owner: &Owner, lease: &ActiveOpLease, seal: bool,
) {
    let action = retirement_action::<Sandbox, Owner, u64>(RetirementObservation::Discovered {
        sandbox, owner, lease, needs_operator_seal: seal,
    });
    let direct = retirement_action::<u64, u64, u64>(RetirementObservation::Discovered {
        sandbox: &17u64, owner: &23u64, lease, needs_operator_seal: false,
    });
    let legacy = retirement_action::<u64, u64, u64>(RetirementObservation::Discovered {
        sandbox: &17u64, owner: &23u64, lease, needs_operator_seal: true,
    });
    assert(direct matches RetirementAction::Publish(target)
        && *target.sandbox == 17 && *target.owner == 23);
    assert(legacy matches RetirementAction::Seal(target)
        && *target.sandbox == 17 && *target.owner == 23);
    assert((action is Seal) == seal && (action is Publish) == !seal);
    match &action {
        RetirementAction::Seal(target) | RetirementAction::Publish(target) => {
            assert(target.sandbox == sandbox && target.owner == owner);
            assert(target.operation_id@ == lease_facts(lease).0
                && target.write_fence == lease_facts(lease).2);
        },
        RetirementAction::Refused(_) => assert(!(action is Refused)),
    }
    let target = RetireSandboxTarget { sandbox: &17u64, owner: &23u64,
        operation_id: "original-retirement", write_fence: 9 };
    let ghost original = target;
    let accepted = retirement_action::<u64, u64, u64>(RetirementObservation::SealReturned {
        target, result: Ok(()),
    });
    let refused = retirement_action(RetirementObservation::SealReturned {
        target: RetireSandboxTarget { sandbox: &17u64, owner: &23u64,
            operation_id: "original-retirement", write_fence: 9 },
        result: Err(41u64),
    });
    assert(refused matches RetirementAction::Refused(error) && error == 41); // checks retirement_sweep_result with retire_sandbox_client::retirement_preserves_discovered_authority in fenced_timeout::retire_sandbox::retirement_seals_before_publication_with_the_discovered_writer
    assert(accepted matches RetirementAction::Publish(pinned) && pinned == original);
}

pub fn retirement_counts_only_terminal_and_preserves_first_error<E>(
    page: Result<usize, E>, publication: Result<RetirementPublication, E>,
) {
    let ghost prior = page;
    let ghost returned = publication;
    let progress = retirement_progress(page, publication);
    let first_refusal = retirement_progress(Ok(4), Err(7u64));
    let second_refusal = retirement_progress(Err(7u64), Err(11));
    let pending = retirement_progress::<u64>(Ok(4), Ok(RetirementPublication::Pending));
    let retired = retirement_progress::<u64>(Ok(4), Ok(RetirementPublication::Retired { purge_after: "deadline".to_string() }));
    assert((prior is Err ==> progress == prior) && first_refusal == Err(7) && second_refusal == Err(7)); // checks retirement_progress_result with retire_sandbox_client::retirement_counts_only_terminal_and_preserves_first_error in fenced_timeout::retire_sandbox::retirement_keeps_the_first_error_and_counts_only_terminal_rows
    assert(pending == Ok(4) && retired == Ok(5));
    assert((progress is Ok) == (prior is Ok && returned is Ok));
    let ghost terminal = returned matches Ok(RetirementPublication::Retired { .. });
    assert(progress is Ok && terminal && prior->Ok_0 < usize::MAX
        ==> progress->Ok_0 as int == prior->Ok_0 as int + 1);
}

pub fn check_retirement_publication_source(
    fence: RetirementFence, lease: Option<&ActiveOpLease>, status: SandboxStatus, operation: &str,
) {
    let source = retirement_publication_source(fence, lease, status, operation);
    let stale = retirement_publication_source(RetirementFence::Stale, None, SandboxStatus::Active, "op");
    let missing = retirement_publication_source(RetirementFence::Current, None, SandboxStatus::Retired, "op");
    let ghost owns = fence is Current && lease is Some
        && lease_facts(lease->0).0 == operation@ && lease_facts(lease->0).1 is RetireSandbox;
    assert((source is StaleFence) == (fence is Stale) && stale is StaleFence && missing is Superseded); // checks retirement_publication_source_result with retire_sandbox_client::check_retirement_publication_source in fenced_timeout::retire_sandbox::retirement_source_requires_the_current_writer
    assert((source is Retiring) == (owns && status is Retiring));
    assert((source is Retired) == (owns && status is Retired));
    assert((source is Superseded) == (!(fence is Stale) && !(owns && (status is Retired || status is Retiring))));
    assert(source matches RetirementPublicationSource::Retiring(actual) ==> lease == Some(actual));
    assert(source matches RetirementPublicationSource::Retired(actual) ==> lease == Some(actual));
}

pub fn check_retirement_finality(observed: RetirementFinality) {
    let step = retirement_finality_action(observed);
    let archive_only = retirement_finality_action(RetirementFinality {
        debts_closed: None, pool_cleanup_pending: None, archive_pending: Some(false),
    });
    let clear = retirement_finality_action(RetirementFinality {
        debts_closed: Some(true), pool_cleanup_pending: Some(false), archive_pending: Some(false),
    });
    assert((step is WriteRetired) == (observed.debts_closed == Some(true) && observed.pool_cleanup_pending == Some(false) && observed.archive_pending == Some(false)) && clear is WriteRetired && archive_only is ReadDebts); // checks retirement_finality_result with retire_sandbox_client::check_retirement_finality in fenced_timeout::retire_sandbox::retirement_waits_for_all_three_finality_reads
    assert((step is ReadDebts) == (observed.debts_closed is None));
    assert((step is ReadPoolCleanup) == (observed.debts_closed == Some(true) && observed.pool_cleanup_pending is None));
    assert((step is ReadArchive) == (observed.debts_closed == Some(true)
        && observed.pool_cleanup_pending == Some(false) && observed.archive_pending is None));
    assert((step is Pending) == !(step is ReadDebts || step is ReadPoolCleanup || step is ReadArchive || step is WriteRetired));
}

pub fn check_retirement_readback(expected: RetirementIdentity<'_>, observed: RetirementIdentity<'_>,
    status: SandboxStatus, deadline: &str, stored: Option<&str>) {
    let answer = retirement_readback_matches(expected, deadline, observed, status, stored);
    let original = RetirementIdentity { sandbox: "s", owner: "o", operation: "id", write_fence: 9 };
    let stale = RetirementIdentity { write_fence: 8, ..original };
    let accepted = retirement_readback_matches(original, "later", original, SandboxStatus::Retired, Some("later"));
    let refused = retirement_readback_matches(original, "later", stale, SandboxStatus::Retired, Some("later"));
    let missing = retirement_readback_matches(original, "later", original, SandboxStatus::Retired, None);
    assert(accepted && !refused && !missing && (answer ==> observed.write_fence == expected.write_fence)); // checks retirement_readback_result with retire_sandbox_client::check_retirement_readback in fenced_timeout::retire_sandbox::retirement_readback_requires_the_exact_postimage
    assert(answer == (status is Retired && observed.sandbox@ == expected.sandbox@
        && observed.owner@ == expected.owner@ && observed.operation@ == expected.operation@
        && observed.write_fence == expected.write_fence && stored is Some && stored->0@ == deadline@));
}


pub fn check_retirement_seal(observed: RetirementSealObservation<'_, u8>) {
    let action = retirement_seal_action(observed);
    let receipt = RetirementIdentity { sandbox: "s", owner: "owner", operation: "op", write_fence: 4 };
    let prefix = RetirementSealPrefix {
        receipt, parent: RetirementIdentity { write_fence: 9, ..receipt },
        kind: MajorOpKind::RetireSandbox,
    };
    let exact = RetirementSealObservation { prefix, origin: Some(4), slot_released: Some(Ok(true)) };
    let accepted = retirement_seal_action(exact);
    let no_release = retirement_seal_action(RetirementSealObservation { slot_released: Some(Err(1u8)), ..exact });
    let wrong_type = retirement_seal_action(RetirementSealObservation { slot_released: Some(Err(2u8)), ..exact });
    let moved = retirement_seal_action(RetirementSealObservation { origin: Some(9), ..exact });
    let waiting = retirement_seal_action(RetirementSealObservation { origin: None, ..exact });
    assert(accepted is ReadExpectedDebts && no_release is Refused && wrong_type is Refused && moved is Refused && waiting is ReadOrigin); // checks retirement_seal_result with retire_sandbox_client::check_retirement_seal in fenced_timeout::retire_sandbox::retirement_seal_preserves_origin_across_takeover
    let ghost receipt = observed.prefix.receipt;
    let ghost parent = observed.prefix.parent;
    let ghost same = observed.prefix.kind is RetireSandbox && receipt.sandbox@ == parent.sandbox@
        && receipt.owner@ == parent.owner@ && receipt.operation@ == parent.operation@
        && receipt.write_fence > 0 && receipt.write_fence <= parent.write_fence;
    let ghost origin = observed.origin == Some(receipt.write_fence);
    assert((action is ReadOrigin) == (same && observed.origin is None));
    assert((action is ReadSlotRelease) == (same && origin && observed.slot_released is None));
    assert((action is ReadExpectedDebts) == (same && origin && observed.slot_released == Some(Ok(true))));
    assert((action is Refused) == !(action is ReadOrigin || action is ReadSlotRelease || action is ReadExpectedDebts));
}


pub fn check_retirement_sweep_gate(stage: RetirementSweepStage<u64, u64>) {
    let ghost observed = stage;
    let action = retirement_sweep_gate(stage);
    let disabled = retirement_sweep_gate::<u64, u64>(RetirementSweepStage::Registration(None));
    let registered = retirement_sweep_gate::<u64, u64>(RetirementSweepStage::Registration(Some(8)));
    let empty = retirement_sweep_gate::<u64, u64>(RetirementSweepStage::PageRows(0));
    let no_placement = retirement_sweep_gate::<u64, u64>(RetirementSweepStage::Row {
        placement: None, reservation: Some(Some(51)),
    });
    let reserved = retirement_sweep_gate::<u64, u64>(RetirementSweepStage::Row {
        placement: Some(true), reservation: Some(Some(51)),
    });
    assert(disabled is Finish && empty is Finish && no_placement is SkipRow && (registered matches RetirementSweepAction::ReadPage(store) && store == 8) && (reserved matches RetirementSweepAction::ExecuteRow(slot) && slot == 51)); // checks retirement_sweep_gate_result with retire_sandbox_client::check_retirement_sweep_gate in fenced_timeout::retire_sandbox::retirement_sweep_reserves_only_eligible_rows
    proof {
        if let RetirementSweepStage::Row { placement, reservation } = observed {
            let eligible = placement == Some(true);
            assert((action is ReserveSlot) == (eligible && reservation is None));
            assert((action is ExecuteRow) == (eligible && (reservation matches Some(Some(_)))));
            assert((action is SkipRow) == (!eligible || reservation == Some(None)));
        }
    }
}

pub fn check_retirement_cursor(cursor: Option<RetirementCursor<'_, u64>>, revision: u64) {
    let ghost observed = cursor;
    let result = retirement_cursor(cursor, revision);
    let old = retirement_cursor(Some(RetirementCursor { cursor: &17u64, placement_revision: 4 }), 5);
    let current = retirement_cursor(Some(RetirementCursor { cursor: &17u64, placement_revision: 5 }), 5);
    assert(old is None && (current matches Some(stored) && *stored == 17)); // checks retirement_cursor_result with retire_sandbox_client::check_retirement_cursor in fenced_timeout::retire_sandbox::retirement_sweep_reserves_only_eligible_rows
    assert((result is Some) == (observed matches Some(stored) && stored.placement_revision == revision));
}


pub fn check_retirement_terminal(stage: RetirementTerminalStage<'_, u64>) {
    let ghost observed = stage;
    let result = retirement_terminal_action(stage);
    let applied = retirement_terminal_action::<u64>(RetirementTerminalStage::Written(RetirementFence::Current));
    let stale = retirement_terminal_action::<u64>(RetirementTerminalStage::Written(RetirementFence::Stale));
    let missing = retirement_terminal_action::<u64>(RetirementTerminalStage::Readback(None));
    let pending = retirement_terminal_action::<u64>(RetirementTerminalStage::Uncertain(&RetirementPublication::Pending));
    assert(applied is RecordEvent && stale is StaleFence && missing is Unconfirmed && pending is Unconfirmed && (result is RecordEvent) == (observed == RetirementTerminalStage::Written(RetirementFence::Current))); // checks retirement_terminal_result with retire_sandbox_client::check_retirement_terminal in fenced_timeout::retire_sandbox::retirement_terminal_records_only_a_confirmed_write
    assert((result is MissingDeadline) == (observed == RetirementTerminalStage::Replay(None)));
    assert((result is CheckParent) == (observed matches RetirementTerminalStage::Parent(Some(_))));
    assert((result is CheckReadback) == (observed matches RetirementTerminalStage::Readback(Some(_))));
}

pub fn check_retirement_write(sandbox: &str, fence: u64, revision: i64, now: &str, purge: &str) {
    let plan = retirement_write(sandbox, fence, revision, now, purge);
    let last = retirement_write("s", 9, i64::MAX - 1, "now", "purge");
    let over = retirement_write("s", 9, i64::MAX, "now", "purge");
    assert(over is None && (last matches Some(write) && write.revision == i64::MAX && write.write_fence == 9 && write.from is Retiring && write.to is Retired)); // checks retirement_write_result with retire_sandbox_client::check_retirement_write in fenced_timeout::retire_sandbox::retirement_terminal_records_only_a_confirmed_write
    assert((plan is None) == (revision == i64::MAX));
    assert(plan matches Some(write) ==> write.sandbox == sandbox && write.write_fence == fence
        && write.revision as int == revision as int + 1 && write.from is Retiring && write.to is Retired
        && write.at == now && write.purge_after == purge);
}


pub fn check_retirement_home_fields(primary: Option<(&u64, bool)>, superseded: Option<&u64>) {
    let selected = retirement_home_fields(primary, superseded);
    let absent = retirement_home_fields(Some((&17u64, true)), Some(&21u64));
    let present = retirement_home_fields(Some((&17u64, false)), None);
    assert(absent.primary is None && absent.superseded == Some(&21u64) && present.primary == Some(&17u64)); // checks retirement_home_fields_result with retire_sandbox_client::check_retirement_home_fields in fenced_timeout::retire_sandbox::retirement_home_plan_keeps_the_exact_stored_evidence
    assert(selected.superseded == superseded);
    assert((selected.primary is Some) == (primary matches Some((_, is_null)) && !is_null));
}

pub fn check_retirement_home_plan(native_cleanup: Option<bool>, attachment: Option<(u64, bool)>) {
    let plan = retirement_home_plan(native_cleanup, attachment);
    let primary = retirement_home_plan(Some(false), Some((23u64, true)));
    let retained = retirement_home_plan(Some(true), Some((23u64, true)));
    let reservation = retirement_home_plan(Some(false), Some((23u64, false)));
    assert((primary.cleanup matches RetirementHomeCleanup::RecordAttachment(id) && id == 23) && retained.cleanup is Keep && reservation.cleanup is RecordReservation && primary.home_released); // checks retirement_home_plan_result with retire_sandbox_client::check_retirement_home_plan in fenced_timeout::retire_sandbox::retirement_home_plan_keeps_the_exact_stored_evidence
    assert(plan.home_released && plan.native_cleaned == (native_cleanup is Some));
    assert((plan.cleanup is Keep) == (native_cleanup != Some(false)));
}


fn make_retirement_cleanup(value: u64) -> (output: Result<u64, u8>)
    ensures output == if value == 31 { Ok(71) } else { Err(17) },
{
    if value == 31 { Ok(71) } else { Err(17) }
}

pub fn check_retirement_home_write(request: &u64, claim: &u64) {
    let first = retirement_home_write(
        Some(RetirementNativeHome { request, claim: Some(claim), cleanup_present: false }),
        false, Some((31, true)), make_retirement_cleanup,
    );
    let retained = retirement_home_write(
        Some(RetirementNativeHome { request, claim: Some(claim), cleanup_present: true }),
        false, Some((80, true)), make_retirement_cleanup,
    );
    let reserved = retirement_home_write(
        Some(RetirementNativeHome { request, claim: Some(claim), cleanup_present: false }),
        true, Some((80, true)), make_retirement_cleanup,
    );
    let refused = retirement_home_write(
        Some(RetirementNativeHome { request, claim: Some(claim), cleanup_present: false }),
        false, Some((80, true)), make_retirement_cleanup,
    );
    let empty = retirement_home_write::<u64, u64, u64, u64, u8>(None, false, Some((80, true)), make_retirement_cleanup);
    let ghost exact =
        (&first matches Ok(out) && out.released && (&out.native matches Some(native)
            && native.cleaned && (&native.cleanup matches RetirementCleanupWrite::Attachment(value) && *value == 71)))
        && (&retained matches Ok(out) && (&out.native matches Some(native) && native.cleanup is Keep))
        && (&reserved matches Ok(out) && (&out.native matches Some(native)
            && (&native.cleanup matches RetirementCleanupWrite::Reservation { request: actual, claim: bound }
                && *actual == request && *bound == Some(claim))))
        && (&refused matches Err(error) && *error == 17)
        && (&empty matches Ok(out) && out.released && out.native.is_none());
    assert(exact); // checks retirement_home_write_result with retire_sandbox_client::check_retirement_home_write in fenced_timeout::retire_sandbox::retirement_home_write_keeps_reservation_attachment_and_error
}

fn validate_retirement_home(home: &u64) -> (out: Result<(), u8>)
    ensures out == if *home == 8 { Err(41) } else { Ok(()) },
{
    if *home == 8 { Err(41) } else { Ok(()) }
}

fn prepare_retirement_home(home: u64) -> (out: Result<u64, u8>)
    ensures out == if home == 4 { Err(27) } else { Ok(8) },
{
    if home == 4 { Err(27) } else { Ok(8) }
}

pub fn check_retirement_home_commit() {
    let original = retirement_home_commit(8, validate_retirement_home, prepare_retirement_home);
    let apply = retirement_home_commit(4, validate_retirement_home, prepare_retirement_home);
    let postimage = retirement_home_commit(5, validate_retirement_home, prepare_retirement_home);
    let valid = retirement_home_commit(
        5, validate_retirement_home,
        |home: u64| -> (out: Result<u64, u8>) ensures out == Ok(home), { Ok(home) },
    );
    let ghost exact = original == Err(41) && apply == Err(27) && postimage == Err(41) && valid == Ok(5);
    assert(exact); // checks retirement_home_commit_result with retire_sandbox_client::check_retirement_home_commit in fenced_timeout::retire_sandbox::retirement_home_validates_preimage_then_exact_postimage
}

pub proof fn retirement_home_write_has_one_answer<
    'a, R, C, A, K, E, F: FnOnce(A) -> Result<K, E>,
>(
    native: &Option<RetirementNativeHome<'a, R, C>>,
    released: bool,
    receipt: &Option<(A, bool)>,
    build: F,
    first: &Result<RetirementHomeWrite<'a, R, C, K>, E>,
    second: &Result<RetirementHomeWrite<'a, R, C, K>, E>,
)
    requires
        retirement_home_cleanup_answers(native, released, receipt, build),
        retirement_home_write_result(native, released, receipt, build, first),
        retirement_home_write_result(native, released, receipt, build, second),
    ensures
        first == second,
{
    match (native, released, receipt) {
        (Some(original), false, Some((attachment, true))) if !original.cleanup_present => {
            match (first, second) {
                (Err(left), Err(right)) => {
                    assert(build.ensures((*attachment,), Err(*left)));
                    assert(build.ensures((*attachment,), Err(*right)));
                    assert(Err::<K, E>(*left) == Err::<K, E>(*right));
                }
                (Ok(left), Err(right)) => {
                    let native_write = left.native->Some_0;
                    assert(native_write.cleanup matches RetirementCleanupWrite::Attachment(value)
                        && build.ensures((*attachment,), Ok(value)));
                    let value = choose|value: K| native_write.cleanup == RetirementCleanupWrite::Attachment(value);
                    assert(build.ensures((*attachment,), Ok(value)));
                    assert(build.ensures((*attachment,), Err(*right)));
                    assert(Ok::<K, E>(value) == Err::<K, E>(*right));
                }
                (Err(left), Ok(right)) => {
                    let native_write = right.native->Some_0;
                    assert(native_write.cleanup matches RetirementCleanupWrite::Attachment(value)
                        && build.ensures((*attachment,), Ok(value)));
                    let value = choose|value: K| native_write.cleanup == RetirementCleanupWrite::Attachment(value);
                    assert(build.ensures((*attachment,), Err(*left)));
                    assert(build.ensures((*attachment,), Ok(value)));
                    assert(Err::<K, E>(*left) == Ok::<K, E>(value));
                }
                (Ok(left), Ok(right)) => {
                    let first_cleanup = left.native->Some_0.cleanup;
                    let second_cleanup = right.native->Some_0.cleanup;
                    assert(first_cleanup matches RetirementCleanupWrite::Attachment(value)
                        && build.ensures((*attachment,), Ok(value)));
                    assert(second_cleanup matches RetirementCleanupWrite::Attachment(value)
                        && build.ensures((*attachment,), Ok(value)));
                    let first_value = choose|value: K| first_cleanup == RetirementCleanupWrite::Attachment(value);
                    let second_value = choose|value: K| second_cleanup == RetirementCleanupWrite::Attachment(value);
                    assert(build.ensures((*attachment,), Ok(first_value)));
                    assert(build.ensures((*attachment,), Ok(second_value)));
                    assert(Ok::<K, E>(first_value) == Ok::<K, E>(second_value));
                }
            }
        }
        _ => {}
    }
}

pub proof fn retirement_home_commit_has_one_answer<
    H, E, V: Fn(&H) -> Result<(), E>, A: FnOnce(H) -> Result<H, E>,
>(
    home: &H,
    validate: V,
    apply: A,
    first: &Result<H, E>,
    second: &Result<H, E>,
)
    requires
        retirement_home_commit_answers(home, validate, apply),
        retirement_home_commit_result(home, validate, apply, first),
        retirement_home_commit_result(home, validate, apply, second),
    ensures
        first == second,
{
    if validate.ensures((home,), Ok(())) {
        if exists|error: E| #[trigger] apply.ensures((*home,), Err(error)) {
            let error = choose|error: E| #[trigger] apply.ensures((*home,), Err(error));
            assert(*first == Err(error));
            assert(*second == Err(error));
        } else {
            assert(exists|next: H| #[trigger] apply.ensures((*home,), Ok(next))) by {
                match first {
                    Ok(exact) => assert(apply.ensures((*home,), Ok(*exact))),
                    Err(error) => {
                        assert(!validate.ensures((home,), Err(*error)));
                        assert(!apply.ensures((*home,), Err(*error)));
                        assert(exists|next: H| #[trigger] apply.ensures((*home,), Ok(next))
                            && validate.ensures((&next,), Err(*error)));
                    }
                }
            }
            let next = choose|next: H| #[trigger] apply.ensures((*home,), Ok(next));
            assert(match first {
                Ok(exact) => *exact == next && validate.ensures((&next,), Ok(())),
                Err(error) => validate.ensures((&next,), Err(*error)),
            });
            assert(match second {
                Ok(exact) => *exact == next && validate.ensures((&next,), Ok(())),
                Err(error) => validate.ensures((&next,), Err(*error)),
            });
            match (first, second) {
                (Ok(_), Err(b)) => {
                    assert(Ok::<(), E>(()) == Err::<(), E>(*b));
                }
                (Err(a), Ok(_)) => {
                    assert(Err::<(), E>(*a) == Ok::<(), E>(()));
                }
                (Err(a), Err(b)) => {
                    assert(Err::<(), E>(*a) == Err::<(), E>(*b));
                }
                _ => {}
            }
        }
    }
}

}
