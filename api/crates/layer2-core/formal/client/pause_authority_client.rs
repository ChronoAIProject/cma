use layer2_core::sandbox::store::pause_authority::*;
use cma_operation_runner::receiver::{ReceiverClaim, ReceiverIdentity, ReceiverQuiescence, ReceiverResource};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase, lease_facts};
use cma_sandbox_domain::status::SandboxStatus;

verus! {

pub fn check_pause_authority(lineage: PauseLineage<'_>, observed: PauseLineage<'_>, target: PauseTarget<'_>, runtime: PauseTarget<'_>) {
    let same = matches_pause_authority(lineage, observed, target, runtime);
    if same {
        let ghost original = lease_facts(lineage.lease);
        let ghost current = lease_facts(observed.lease);
        assert(observed.sandbox@ == lineage.sandbox@);
        assert(current.0 == original.0 && current.1 as u8 == original.1 as u8);
        let ghost current_origin = match current.3 { Some(fence) => fence, None => current.2 };
        let ghost original_origin = match original.3 { Some(fence) => fence, None => original.2 };
        assert(current_origin == original_origin);
        assert(current.6 == original.6);
        assert(runtime.runtime@ == target.runtime@ && runtime.home@ == target.home@);
        assert(runtime.generation == target.generation && runtime.boot@ == target.boot@);
    }
}

pub fn check_pause_authority_known_row(original: &ActiveOpLease, successor: &ActiveOpLease, wrong_origin: &ActiveOpLease)
    requires
        lease_facts(original) == ("pause"@, MajorOpKind::PauseSandbox, 11u64, None, "old"@, 15i64, 73i64, OpExecPhase::Executing),
        lease_facts(successor) == ("pause"@, MajorOpKind::PauseSandbox, 12u64, Some(11u64), "new"@, 20i64, 73i64, OpExecPhase::FencingRollback),
        lease_facts(wrong_origin) == ("pause"@, MajorOpKind::PauseSandbox, 12u64, Some(10u64), "new"@, 20i64, 73i64, OpExecPhase::FencingRollback),
{
    let admitted = PauseLineage { sandbox: "sbx_a", lease: original };
    let current = PauseLineage { sandbox: "sbx_a", lease: successor };
    let other = PauseLineage { sandbox: "sbx_a", lease: wrong_origin };
    let target = PauseTarget { runtime: "pod-a", boot: "boot-a", generation: 3, home: "home-a" };
    let replacement = PauseTarget { runtime: "pod-a", boot: "boot-b", generation: 3, home: "home-a" };
    proof { reveal_strlit("boot-a"); reveal_strlit("boot-b"); }
    let wrong_boot = matches_pause_authority(admitted, current, target, replacement);
    assert(!wrong_boot); // checks pause_authority_result with check_pause_authority_known_row in pause_authority_requires_the_original_boot_and_fence
    let wrong_origin = matches_pause_authority(admitted, other, target, target);
    assert(!wrong_origin);
    let exact = matches_pause_authority(admitted, current, target, target);
    assert(exact);
}

pub fn check_retained_pause_target(runtime: Option<PauseRuntimeObservation<'_>>, home: Option<&str>) {
    let actual = retained_pause_target(runtime, home);
    proof {
        if let Some(target) = actual {
            assert(runtime is Some && home is Some);
            assert(runtime->Some_0.boot is Some);
            assert(runtime->Some_0.runtime@ == target.runtime@);
        }
    }
}

pub fn check_retained_pause_target_fields() {
    let runtime = PauseRuntimeObservation { runtime: "runtime-a", boot: Some("boot-a"), generation: Some(7) };
    let target = retained_pause_target(Some(runtime), Some("home-a"));
    assert(target is Some && target->Some_0.generation == 7); // checks retained_pause_target_result with check_retained_pause_target_fields in retained_pause_target_preserves_fields_and_requires_all_of_them
    assert(target->Some_0.runtime@ == "runtime-a"@);
    assert(target->Some_0.boot@ == "boot-a"@);
    assert(target->Some_0.home@ == "home-a"@);
    let incomplete = PauseRuntimeObservation { runtime: "runtime-a", boot: None, generation: Some(7) };
    let refused = retained_pause_target(Some(incomplete), Some("home-a"));
    assert(refused is None);
}

pub fn check_observed_pause_lease_returns_current(
    admitted: ReceiverClaim<'_>, sandbox: &str, lease: Option<&ActiveOpLease>,
    runtime: Option<PauseRuntimeObservation<'_>>, home: Option<&str>,
) {
    let actual = observed_pause_lease(admitted, sandbox, lease, runtime, home);
    proof {
        if let Some(found) = actual {
            assert(lease == Some(found));
            assert(admitted.sandbox@ == sandbox@);
            assert(home is Some);
            assert(lease_facts(found).6 == lease_facts(admitted.lease).6);
        }
    }
}

pub fn check_observed_pause_lease_known_row(lease: &ActiveOpLease) {
    let admitted = ReceiverClaim {
        sandbox: "sbx_a",
        resource: ReceiverResource::Sandbox,
        target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
            runtime: "runtime-a", boot: "boot-a", home: "home-a",
        }),
        lease, epoch: 0, generation: 3, attempt: 0,
    };
    let incomplete = PauseRuntimeObservation { runtime: "runtime-a", boot: None, generation: Some(3) };
    let absent = observed_pause_lease(admitted, "sbx_a", Some(lease), Some(incomplete), Some("home-a"));
    assert(absent is None);
    let runtime = PauseRuntimeObservation { runtime: "runtime-a", boot: Some("boot-a"), generation: Some(3) };
    let absent = observed_pause_lease(admitted, "sbx_a", Some(lease), Some(runtime), None);
    assert(absent is None);
    let runtime = PauseRuntimeObservation { runtime: "runtime-a", boot: Some("boot-a"), generation: Some(3) };
    proof { reveal_strlit("home-a"); reveal_strlit("home-b"); }
    let wrong_home = observed_pause_lease(admitted, "sbx_a", Some(lease), Some(runtime), Some("home-b"));
    assert(wrong_home is None);
    let runtime = PauseRuntimeObservation { runtime: "runtime-a", boot: Some("boot-a"), generation: Some(3) };
    let actual = observed_pause_lease(admitted, "sbx_a", Some(lease), Some(runtime), Some("home-a"));
    assert(actual == Some(lease)); // checks observed_pause_lease_result with check_observed_pause_lease_known_row in observed_pause_lease_needs_the_complete_pinned_target
}

pub fn check_pause_marker_claim(admitted: ReceiverClaim<'_>, stored: &ActiveOpLease, requested: ReceiverClaim<'_>) {
    let allowed = matches_pause_marker_claim(admitted, stored, requested);
    if allowed {
        let ghost current = lease_facts(stored);
        let ghost earlier = lease_facts(requested.lease);
        assert(admitted.attempt == requested.attempt);
        assert(admitted.generation == requested.generation);
        assert(admitted.sandbox@ == requested.sandbox@);
        assert(current.0 == earlier.0 && current.2 == earlier.2 && current.6 == earlier.6);
        assert(current.5 >= earlier.5);
    }
}

pub fn check_pause_marker_claim_known_row(executing: &ActiveOpLease, marked: &ActiveOpLease)
    requires
        lease_facts(executing) == ("pause"@, MajorOpKind::PauseSandbox, 1u64, None, "owner"@, 6_000i64, 31_000i64, OpExecPhase::Executing),
        lease_facts(marked) == ("pause"@, MajorOpKind::PauseSandbox, 1u64, None, "owner"@, 6_000i64, 31_000i64, OpExecPhase::FencingRollback),
{
    let context = ReceiverClaim {
        sandbox: "sbx_a",
        resource: ReceiverResource::Sandbox,
        target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity { runtime: "runtime-a", boot: "boot-a", home: "home-a" }),
        lease: executing, epoch: 0, generation: 3, attempt: 0,
    };
    let marked_request = ReceiverClaim { lease: marked, ..context };
    let exact = matches_pause_marker_claim(context, executing, context);
    assert(exact);
    let replay = matches_pause_marker_claim(context, marked, context);
    assert(replay);
    let wrong_phase = matches_pause_marker_claim(context, executing, marked_request);
    assert(!wrong_phase);
    let wrong_epoch = ReceiverClaim { epoch: 1, ..marked_request };
    let result = matches_pause_marker_claim(context, marked, wrong_epoch);
    assert(!result); // checks pause_marker_claim_result with check_pause_marker_claim_known_row in pause_marker_claim_checks_the_current_lease_and_complete_context
}

pub fn check_expired_pause_claim(incumbent: &str, next: &str, expiry: i64, now: i64) {
    let actual = expired_pause_claim(incumbent, next, expiry, now);
    proof {
        if actual is Reacquire {
            assert(now >= expiry && incumbent@ == next@);
        }
        if actual is TakeOver {
            assert(now >= expiry && incumbent@ != next@);
        }
        reveal_strlit("old");
        reveal_strlit("new");
    }
    let boundary = expired_pause_claim("same", "same", 15, 15);
    assert(boundary is Reacquire); // checks expired_pause_claim_result with check_expired_pause_claim in expired_pause_claim_selects_exact_expiry_and_successor_member
    let early = expired_pause_claim("old", "new", 15, 14);
    assert(early is Live);
    let takeover = expired_pause_claim("old", "new", 15, 15);
    assert(takeover is TakeOver);
}

pub fn check_pause_lease_advance(incumbent: &ActiveOpLease, member: String, now: i64) {
    let ghost requested = member@;
    let actual = advance_expired_pause_lease(incumbent, member, now);
    if let PauseLeaseAdvance::Install(successor) = actual {
        assert(lease_facts(&successor).0 == lease_facts(incumbent).0);
        assert(lease_facts(&successor).4 == requested);
        assert(lease_facts(&successor).6 == lease_facts(incumbent).6);
        assert(lease_facts(&successor).7 == lease_facts(incumbent).7);
    }
}

pub fn check_pause_lease_advance_known_row(admitted: &ActiveOpLease, early_member: String, late_member: String)
    requires
        lease_facts(admitted) == ("pause"@, MajorOpKind::PauseSandbox, 1u64, None, "owner"@, 6_000i64, 31_000i64, OpExecPhase::FencingRollback),
        early_member@ == "receiver"@,
        late_member@ == "receiver"@,
{
    proof { reveal_strlit("pause"); reveal_strlit("owner"); reveal_strlit("receiver"); }
    let early = advance_expired_pause_lease(admitted, early_member, 5_999);
    assert(early is StillLive);
    let late = advance_expired_pause_lease(admitted, late_member, 31_001);
    assert(late is Install);
    if let PauseLeaseAdvance::Install(successor) = late {
        assert(lease_facts(&successor).6 == 31_000); // checks pause_lease_advance_result with check_pause_lease_advance_known_row in pause_lease_advance_keeps_origin_deadline_and_phase
        assert(lease_facts(&successor).2 == 2);
        assert(lease_facts(&successor).3 == Some(1u64));
        assert(lease_facts(&successor).4 == "receiver"@);
    }
}

pub fn check_pause_claim_eligible(status: SandboxStatus, stored: Option<&ActiveOpLease>) {
    let actual = pause_claim_lease(status, stored);
    proof {
        if let Some(lease) = actual {
            assert(stored == Some(lease));
            assert(lease_facts(lease).1 == MajorOpKind::PauseSandbox);
        }
    }
}

pub fn check_pause_claim_eligible_known_row(pause: &ActiveOpLease, revive: &ActiveOpLease)
    requires lease_facts(pause).1 == MajorOpKind::PauseSandbox,
        lease_facts(revive).1 == MajorOpKind::ReviveSandbox,
{
    let missing = pause_claim_lease(SandboxStatus::Pausing, None);
    assert(missing is None);
    let wrong_kind = pause_claim_lease(SandboxStatus::Pausing, Some(revive));
    assert(wrong_kind is None);
    let settled = pause_claim_lease(SandboxStatus::Paused, Some(pause));
    assert(settled is None); // checks pause_claim_eligible with check_pause_claim_eligible_known_row in pause_claim_lease_accepts_only_an_in_flight_pause
    let active = pause_claim_lease(SandboxStatus::Pausing, Some(pause));
    assert(active == Some(pause));
}

pub fn check_pause_admission_lease_uses_the_staged_row(
    previous: SandboxStatus, staged: SandboxStatus, lease: Option<&ActiveOpLease>,
) {
    let actual = pause_admission_lease(previous, staged, lease);
    proof {
        if let PauseAdmissionLease::Park(found) = actual {
            assert(previous is Active && staged is Pausing);
            assert(lease == Some(found));
        }
    }
}

pub fn check_pause_admission_lease_known_transition(lease: &ActiveOpLease, other: &ActiveOpLease)
    requires lease_facts(lease).1 == MajorOpKind::PauseSandbox,
        lease_facts(other).1 == MajorOpKind::ReviveSandbox,
{
    let replay = pause_admission_lease(SandboxStatus::Pausing, SandboxStatus::Pausing, Some(lease));
    assert(replay is Unchanged);
    let active = pause_admission_lease(SandboxStatus::Active, SandboxStatus::Pausing, Some(lease));
    assert(active == PauseAdmissionLease::Park(lease)); // checks pause_admission_lease_result with check_pause_admission_lease_known_transition in pause_admission_only_parks_agents_on_a_fresh_pause_transition
    let missing = pause_admission_lease(SandboxStatus::Active, SandboxStatus::Pausing, None);
    assert(missing is Missing);
    let wrong_kind = pause_admission_lease(SandboxStatus::Active, SandboxStatus::Pausing, Some(other));
    assert(wrong_kind is Missing);
}

pub fn check_pause_lease_lookup(expected: &ActiveOpLease, renewed: &ActiveOpLease, other: &ActiveOpLease)
    requires lease_facts(expected).2 == 7,
        lease_facts(renewed).2 == 7,
        lease_facts(other).2 == 8,
{
    let absent = lookup_pause_lease(expected, None);
    assert(absent is Missing);
    let stale = lookup_pause_lease(expected, Some(other));
    assert(stale is StaleFence); // checks pause_lease_lookup_result with check_pause_lease_lookup in pause_lease_lookup_distinguishes_missing_stale_and_current_fences
    let same = lookup_pause_lease(expected, Some(renewed));
    assert(same == PauseLeaseLookup::Current(renewed));
}

pub fn check_pause_claim_member(member: &str) {
    proof {
        reveal_strlit("");
        reveal_strlit(" ");
        reveal_strlit("席");
    }
    let selected = valid_pause_claim_member(member);
    let empty = valid_pause_claim_member("");
    let space = valid_pause_claim_member(" ");
    let unicode = valid_pause_claim_member("席");
    assert(selected == (member@.len() > 0) && !empty && space && unicode); // checks pause_claim_member_result with check_pause_claim_member in expired_pause_claim_rejects_an_empty_member_before_reading_the_expected_lease
}

} // verus!
