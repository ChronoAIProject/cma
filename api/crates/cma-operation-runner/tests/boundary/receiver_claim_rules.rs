use cma_operation_runner::fenced_timeout::{Confirmed, PhaseBError};
use cma_operation_runner::receiver::TakeoverTarget;
use cma_operation_runner::receiver_claim_rules::*;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    placement::WorkScope,
    status::SandboxStatus,
};

fn scope(buckets: &[u16]) -> WorkScope<'_> {
    WorkScope {
        member_instance_id: "first-member",
        protocol: 1,
        buckets,
        placement_revision: 4,
    }
}

#[test]
fn a_worker_reads_and_claims_only_an_admitted_candidate() {
    let scope = scope(&[7, 9]);
    assert!(candidate_admitted(&scope, "sandbox", "sandbox", 4, 7, 7));
    assert!(!candidate_admitted(&scope, "child", "sandbox", 4, 7, 7));
    assert!(!candidate_admitted(&scope, "sandbox", "sandbox", 3, 7, 7));
    assert!(!candidate_admitted(&scope, "sandbox", "sandbox", 4, 8, 8));
    assert!(!candidate_admitted(&scope, "sandbox", "sandbox", 4, 7, 9));

    let pause = MajorOpKind::PauseSandbox;
    assert!(incumbent_claimable(None, "first", pause, true));
    assert!(incumbent_claimable(Some("first"), "first", pause, true));
    assert!(!incumbent_claimable(Some("second"), "first", pause, true));
    assert!(!incumbent_claimable(Some("first"), "first", pause, false));
    assert!(!incumbent_claimable(
        None,
        "first",
        MajorOpKind::RetireSandbox,
        true
    ));
}

#[test]
fn only_confirmed_writes_and_renewals_keep_a_claim() {
    assert_eq!(confirmed_value(Confirmed::Applied(3)), Some(3));
    assert_eq!(confirmed_value(Confirmed::Replayed(4)), Some(4));
    assert_eq!(confirmed_value(Confirmed::<u8>::StaleFence), None);
    assert_eq!(confirmed_value(Confirmed::<u8>::Superseded), None);

    let held = |claim, renewed| Some(HeldClaim { claim, renewed });
    assert_eq!(renewed_claim(LeaseRenewal::Renewed(2), 1), held(2, true));
    assert_eq!(renewed_claim(LeaseRenewal::AtDeadline, 1), held(1, false));
    assert_eq!(renewed_claim(LeaseRenewal::Mismatch, 1), None);
}

#[test]
fn the_provider_entry_reads_only_its_own_evidence() {
    type Attempt = Result<u8, PhaseBError<u8, u8>>;
    for (observed, expected) in [
        (Ok(3), StoppedSource::Observed(3)),
        (Err(PhaseBError::CustodyLost), StoppedSource::Yield),
        (Err(PhaseBError::RetryAfter(1)), StoppedSource::Yield),
        (
            Err(PhaseBError::RetryNativeHomeAt {
                ready_at: 1,
                class: None,
            }),
            StoppedSource::Yield,
        ),
        (
            Err(PhaseBError::RetainedRuntimeUnverified),
            StoppedSource::RuntimeUnverified,
        ),
        (Err(PhaseBError::Fatal), StoppedSource::Unqualified),
        (
            Err(PhaseBError::CreateCredentialExpiry),
            StoppedSource::Unqualified,
        ),
    ] {
        let observed: Attempt = observed;
        assert_eq!(stopped_source(observed), expected);
    }
    assert!(unpublished_target_read(false));
    assert!(!unpublished_target_read(true));
    assert_eq!(stopped_source_window(Some(5), false), Some(5));
    assert_eq!(stopped_source_window(Some(5), true), None);
    assert_eq!(stopped_source_window(None::<u8>, false), None);
}

#[test]
fn a_challenge_needs_the_scanned_placement() {
    let scope = scope(&[7]);
    assert!(candidate_still_placed(Some(&scope), 4, 4, 7, 7));
    assert!(!candidate_still_placed(Some(&scope), 5, 4, 7, 7));
    assert!(!candidate_still_placed(Some(&scope), 4, 5, 7, 7));
    assert!(!candidate_still_placed(Some(&scope), 4, 4, 8, 8));
    assert!(!candidate_still_placed(None, 4, 4, 7, 7));

    assert!(claim_reread(true, 0));
    assert!(claim_reread(false, 1));
    assert!(!claim_reread(false, 0));
}

#[test]
fn the_entry_witness_names_the_confirmed_custody() {
    use MajorOpKind::{PauseSandbox, ProvisionSandbox, ReviveSandbox};
    use OpExecPhase::{Executing, FencingRollback};

    let custody = Some("custody_confirmed");
    let undispatched = Some("undispatched_create_confirmed");
    assert_eq!(entry_witness(PauseSandbox, Executing, true), custody);
    assert_eq!(entry_witness(ReviveSandbox, Executing, true), None);
    assert_eq!(entry_witness(PauseSandbox, FencingRollback, true), None);
    assert_eq!(
        entry_witness(ProvisionSandbox, Executing, false),
        undispatched
    );
    assert_eq!(
        entry_witness(ProvisionSandbox, FencingRollback, false),
        None
    );
}

#[test]
fn the_end_of_a_placement_names_its_reason() {
    assert_eq!(placement_end(None), "placement expired or withdrawn");
    assert_eq!(placement_end(Some(false)), "shard left the lease member");
    assert_eq!(
        placement_end(Some(true)),
        "placement deadline passed or its watch closed"
    );
}

#[test]
fn a_launch_permit_is_replayed_only_for_its_transition() {
    use ReplayedTransition::{Resume, Suspend};

    assert_eq!(replayed_permit(Some((Suspend, 3)), Suspend), Some(3));
    assert_eq!(replayed_permit(Some((Resume, 4)), Resume), Some(4));
    assert_eq!(replayed_permit(Some((Suspend, 3)), Resume), None);
    assert_eq!(replayed_permit(Some((Resume, 4)), Suspend), None);
    assert_eq!(replayed_permit(None::<(_, u8)>, Suspend), None);
}

#[test]
fn an_operation_grant_needs_its_exact_holder() {
    assert!(operation_custody_entry(true, 1, "member", "member"));
    assert!(!operation_custody_entry(false, 1, "member", "member"));
    assert!(!operation_custody_entry(true, 0, "member", "member"));
    assert!(!operation_custody_entry(true, 1, "other", "member"));
}

#[test]
fn a_grant_is_kept_only_with_its_exact_pin() {
    let pinned = GrantPin {
        handle: "runtime",
        sandbox: "sandbox",
        generation: 2,
        boot: "boot",
        home: "home",
        member: "member",
        epoch: 3,
        write_fence: 5,
    };
    assert!(grant_kept(pinned, pinned));
    for changed in [
        GrantPin {
            handle: "other",
            ..pinned
        },
        GrantPin {
            sandbox: "other",
            ..pinned
        },
        GrantPin {
            generation: 3,
            ..pinned
        },
        GrantPin {
            boot: "other",
            ..pinned
        },
        GrantPin {
            home: "other",
            ..pinned
        },
        GrantPin {
            member: "other",
            ..pinned
        },
        GrantPin { epoch: 4, ..pinned },
        GrantPin {
            write_fence: 6,
            ..pinned
        },
    ] {
        assert!(!grant_kept(pinned, changed), "{changed:?}");
    }
    assert!(active_grant_kept(3, 5, 3, 5));
    assert!(!active_grant_kept(3, 5, 4, 5));
    assert!(!active_grant_kept(3, 5, 3, 6));

    assert_eq!(grant_read(false, false), GrantRead::ObserveOperation);
    assert_eq!(grant_read(false, true), GrantRead::ObserveOperation);
    assert_eq!(grant_read(true, true), GrantRead::RenewActive);
    assert_eq!(grant_read(true, false), GrantRead::ReadActive);
}

#[test]
fn only_a_cold_create_can_be_undispatched() {
    use MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox};

    let allocation = |claim_present, controller_present| TakeoverTarget::Allocation {
        claim_present,
        controller_present,
    };
    for (kind, target, expected) in [
        (ProvisionSandbox, allocation(false, false), true),
        (ProvisionSandbox, allocation(true, false), false),
        (ProvisionSandbox, allocation(false, true), false),
        (ClaimPreparedSandbox, allocation(false, false), false),
        (ProvisionSandbox, TakeoverTarget::RetainedRuntime, false),
        (ProvisionSandbox, TakeoverTarget::AgentSlot, false),
    ] {
        assert_eq!(undispatched_create_source(kind, target), expected);
    }
    assert_eq!(
        undispatched_create_read(OpExecPhase::Executing),
        UndispatchedCreateRead::Unbound
    );
    assert_eq!(
        undispatched_create_read(OpExecPhase::FencingRollback),
        UndispatchedCreateRead::Rollback
    );
    assert_eq!(
        cold_create_evidence(Some(3)),
        ColdCreateEvidence::BoundNative(3)
    );
    assert_eq!(
        cold_create_evidence(None::<u8>),
        ColdCreateEvidence::AllocatedRow
    );
}

#[test]
fn a_receiver_needs_its_exact_parent_and_home() {
    for (status, expected) in [
        (SandboxStatus::Active, ReceiverParent::Active),
        (SandboxStatus::Provisioning, ReceiverParent::Creating),
        (SandboxStatus::Pausing, ReceiverParent::NoReceiver),
        (SandboxStatus::Reviving, ReceiverParent::NoReceiver),
        (SandboxStatus::Rotating, ReceiverParent::NoReceiver),
        (SandboxStatus::Retiring, ReceiverParent::NoReceiver),
    ] {
        assert_eq!(receiver_parent(status), expected);
    }
    assert!(created_generation(Some(2), 2));
    assert!(!created_generation(Some(1), 2));
    assert!(!created_generation(None, 2));

    assert!(cold_native_binding(Some(2), 2, true, "bound", "bound"));
    assert!(!cold_native_binding(Some(1), 2, true, "bound", "bound"));
    assert!(!cold_native_binding(Some(2), 2, false, "bound", "bound"));
    assert!(!cold_native_binding(Some(2), 2, true, "other", "bound"));

    for (claim, authority, pool, expected) in [
        (false, false, false, HomeEvidence::Unclaimed),
        (false, false, true, HomeEvidence::Refuse),
        (false, true, false, HomeEvidence::Refuse),
        (true, false, false, HomeEvidence::Refuse),
        (true, true, false, HomeEvidence::CompareClaim),
        (true, true, true, HomeEvidence::CompareClaim),
    ] {
        assert_eq!(home_evidence(claim, authority, pool), expected);
    }
    assert!(retained_receiver(true, "runtime"));
    assert!(!retained_receiver(true, ""));
    assert!(!retained_receiver(false, "runtime"));
}

#[test]
fn a_renewal_keeps_the_reason_of_its_end() {
    assert_eq!(renewal_placement(Some(true)), Ok(()));
    assert_eq!(renewal_placement(Some(false)), Err("its placement changed"));
    assert_eq!(renewal_placement(None), Err("its placement is unavailable"));

    type Renewed = Result<Option<u8>, &'static str>;
    for (renewed, placed, expected) in [
        (Ok(Some(3)), true, RenewalAnswer::Continue(3)),
        (Ok(Some(3)), false, RenewalAnswer::PlacementChanged),
        (Ok(None), true, RenewalAnswer::NotProved),
        (Ok(None), false, RenewalAnswer::NotProved),
        (Err("store"), true, RenewalAnswer::Unavailable("store")),
        (Err("store"), false, RenewalAnswer::Unavailable("store")),
    ] {
        let renewed: Renewed = renewed;
        assert_eq!(renewal_answer(renewed, placed), expected);
    }
}

#[test]
fn a_held_reply_waits_for_the_proved_renewal() {
    assert_eq!(renewed_send(None::<u8>, true), RenewedSend::End);
    assert_eq!(renewed_send(None::<u8>, false), RenewedSend::End);
    assert_eq!(renewed_send(Some(3), true), RenewedSend::ReturnReply);
    assert_eq!(renewed_send(Some(3), false), RenewedSend::Wait(3));
    assert!(reply_waits(true));
    assert!(!reply_waits(false));
    assert_eq!(later_deadline(3, 5, 1), 5);
    assert_eq!(later_deadline(5, 3, 0), 5);
}

#[test]
fn a_grant_ends_at_its_earlier_limit() {
    assert_eq!(earlier_deadline(7, 4, 3), 4);
    assert_eq!(earlier_deadline(4, 7, 0), 4);
}

#[test]
fn only_a_dispatched_create_lends_its_receiver() {
    assert!(created_receiver_lent(false));
    assert!(!created_receiver_lent(true));
}
