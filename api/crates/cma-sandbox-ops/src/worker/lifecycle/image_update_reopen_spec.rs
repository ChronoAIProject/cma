use cma_sandbox_domain::lease::{lease_facts, lease_renews_rule};

verus! {

pub open spec fn image_reopen_publication_rule(
    leg: ImageUpdateLeg, attempt: ReopenAttempt, allowed: bool,
) -> bool {
    allowed <==> match leg {
        ImageUpdateLeg::Target => attempt is UpdateTarget,
        ImageUpdateLeg::Rollback => attempt is UpdateRollback,
    }
}

pub open spec fn image_reopen_publication_lease_rule(
    admitted: &ActiveOpLease, observed: &ActiveOpLease, matched: bool,
) -> bool {
    let a = lease_facts(admitted);
    let b = lease_facts(observed);
    matched <==> (a.0, a.1, a.2, a.3, a.4, a.6, a.7) == (b.0, b.1, b.2, b.3, b.4, b.6, b.7)
}

pub open spec fn image_reopen_authority_rule<T>(
    current: Option<T>, pending: bool, authority: Option<T>,
) -> bool {
    (pending && authority.is_none()) || (!pending && authority == current)
}

pub open spec fn image_reopen_custody_material_rule<T>(
    observed: Result<Option<T>, CredentialCustodyError>,
    result: Result<T, ImageUpdateRefusal>,
) -> bool {
    &&& (result is Ok) <==> (observed is Ok && observed->Ok_0 is Some)
    &&& (result is Ok) ==> result->Ok_0 == observed->Ok_0->Some_0
    &&& (result == Err(ImageUpdateRefusal::RetryAfterSeconds(1))) <==>
        (observed is Err && observed->Err_0 is Unavailable)
    &&& (result == Err(ImageUpdateRefusal::Fatal)) <==>
        (observed == Ok(None) || (observed is Err && !(observed->Err_0 is Unavailable)))
}

pub open spec fn image_reopen_deadline_rule(
    attempt: ReopenAttempt, operation_deadline_ms: i64, managed: bool,
    expires: Option<u64>, admitted: Option<i64>,
) -> bool {
    let leg = match attempt {
        ReopenAttempt::Revive => None,
        ReopenAttempt::UpdateTarget => Some(operation_deadline_ms),
        ReopenAttempt::UpdateRollback { deadline_at_ms } => Some(deadline_at_ms),
    };
    match leg {
        None => admitted.is_none(),
        Some(deadline) => {
            let covers_leg = exists|expiry: u64| expires == Some(expiry)
                && deadline >= 0 && expiry as int > deadline as int / 1_000;
            admitted == if !managed || covers_leg { Some(deadline) } else { None }
        },
    }
}

pub open spec fn image_reopen_live_custody_rule(
    earlier: &ActiveOpLease, observed: Option<ActiveOpLease>, sampled_ms: i64,
    admitted: Option<ActiveOpLease>,
) -> bool {
    match observed {
        None => admitted.is_none(),
        Some(lease) =>
            if lease_renews_rule(earlier, &lease, true) && sampled_ms < lease_facts(&lease).5 {
                admitted == Some(lease)
            } else {
                admitted.is_none()
            },
    }
}

pub open spec fn image_update_boot_ready_rule(
    previous: Option<&str>, observed: &str, installed: bool, restore_pending: bool, admitted: bool,
) -> bool {
    admitted <==> installed && !restore_pending
        && (previous is None || previous->Some_0@ != observed@)
}

} // verus!
