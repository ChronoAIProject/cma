verus! {

/// The comparison of these two values has at most one answer.
#[verifier::prophetic]
pub open spec fn one_comparison<A, F: FnOnce(A, A) -> bool>(same: F, left: A, right: A) -> bool {
    !(same.ensures((left, right), true) && same.ensures((left, right), false))
}

/// The late read of a text has at most one result, with its characters or its error.
#[verifier::prophetic]
pub open spec fn one_text<E, F: FnOnce() -> Result<String, E>>(read: F) -> bool {
    forall|one: Result<String, E>, other: Result<String, E>| #[trigger] read.ensures((), one) && #[trigger] read.ensures((), other)
        ==> match (one, other) { (Ok(a), Ok(b)) => a@ == b@, (Err(a), Err(b)) => a == b, _ => false }
}

pub open spec fn revision_follows_rule(expected: u64, saved: u64, follows: bool) -> bool {
    follows <==> saved as int == expected as int + 1
}

pub open spec fn missing_row_rule(exists: bool, missing: MissingRow) -> bool {
    match missing {
        MissingRow::OtherSchema => exists,
        MissingRow::Absent => !exists,
    }
}

#[verifier::prophetic]
pub open spec fn row_is_expected_rule<I, M, O: FnOnce(&I, &I) -> bool, F: FnOnce(&M, &M) -> bool>(
    current: &SavedRow<'_, I, M>, next: &SavedRow<'_, I, M>, expected_revision: u64, same_origin: O, same_machine: F, expected: bool,
) -> bool {
    if expected {
        current.revision == expected_revision
            && same_origin.ensures((current.image_origin, next.image_origin), true)
            && same_machine.ensures((current.machine_image, next.machine_image), true)
    } else {
        current.revision != expected_revision
            || same_origin.ensures((current.image_origin, next.image_origin), false)
            || same_machine.ensures((current.machine_image, next.machine_image), false)
    }
}

#[verifier::prophetic]
pub open spec fn release_to_fence_rule<C, Q, R, L, F: FnOnce(Q, Q) -> bool>(
    command: Option<C>, current: Q, next: Q, same: F, release: Option<R>, lane: Option<L>, fenced: Option<(R, L)>,
) -> bool {
    match fenced {
        Some(fenced) => command is None && same.ensures((current, next), false)
            && release == Some(fenced.0) && lane == Some(fenced.1),
        None => command is Some || same.ensures((current, next), true) || release is None || lane is None,
    }
}

pub open spec fn staged_revive_rule<C>(command: Option<C>, current: SandboxStatus, next: SandboxStatus, staged: Option<C>) -> bool {
    staged == if current is Paused && next is Reviving { command } else { None::<C> }
}

pub open spec fn repaired_launch_rule(
    current: SandboxStatus, next: SandboxStatus, launch: Option<&str>, repaired: Option<&str>,
) -> bool {
    repaired == if current is Failed && next is Provisioning { launch } else { None::<&str> }
}

#[verifier::prophetic]
pub open spec fn repair_admitted_rule<E, F: FnOnce() -> Result<String, E>>(
    claim: RepairClaim<'_>, member: F, admitted: Result<bool, E>,
) -> bool {
    if claim.change == Some((SandboxStatus::Failed, SandboxStatus::Provisioning)) {
        exists|owner: Result<String, E>| #[trigger] member.ensures((), owner) && match owner {
            Ok(owner) => admitted == Ok::<bool, E>(claim.owner_member@ == owner@ && claim.operation_id@ == claim.derived_operation_id@),
            Err(error) => admitted == Err::<bool, E>(error),
        }
    } else {
        admitted == Ok::<bool, E>(false)
    }
}

#[verifier::prophetic]
pub open spec fn repair_follows_rule<S, F: FnOnce(&S, &S) -> bool>(repaired: Option<&S>, next: &S, same: F, follows: bool) -> bool {
    match repaired {
        Some(repaired) => same.ensures((repaired, next), follows),
        None => !follows,
    }
}

pub open spec fn save_failure_rule(duplicate_key: bool, failure: SaveFailure) -> bool {
    match failure {
        SaveFailure::Duplicate => duplicate_key,
        SaveFailure::Driver => !duplicate_key,
    }
}

/// The admission time of this lease, when it fits the stored width.
pub open spec fn admitted_at<L>(lease: Option<(L, i64)>, lease_ms: u128) -> Option<int> {
    if lease is Some && lease_ms <= i64::MAX && (lease->0).1 - lease_ms >= i64::MIN { Some((lease->0).1 - lease_ms) } else { None }
}

pub open spec fn repair_guard_rule<L>(owner: CredentialOwner, lease: Option<(L, i64)>, lease_ms: u128, guard: RepairGuard<L>) -> bool {
    let issued = owner is Managed || owner is ManagedConnection;
    match guard {
        RepairGuard::NotIssued => !issued,
        RepairGuard::Refused => issued && admitted_at(lease, lease_ms) is None,
        RepairGuard::Placed { lease: placed, admitted_at_ms } => issued && lease is Some && placed == (lease->0).0 && admitted_at(lease, lease_ms) == Some(admitted_at_ms as int),
    }
}

}
