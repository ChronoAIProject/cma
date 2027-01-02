verus! {

pub open spec fn custody_clock_rule(
    kind: MajorOpKind, phase: OpExecPhase, recovery: bool, clock: Option<CustodyClock>,
) -> bool {
    match clock {
        None => !(kind is StartAgent) || !recovery && !(phase is Executing),
        Some(CustodyClock::LeaseOnly) => kind is StartAgent && recovery,
        Some(CustodyClock::UntilDeadline) => kind is StartAgent && !recovery && phase is Executing,
    }
}

pub open spec fn startup_epoch_rule(stored: StoredEpoch, claimed: StoredEpoch, same: bool) -> bool {
    same <==> {
        ||| stored is Null && claimed is Null
        ||| (stored matches StoredEpoch::Number(epoch) && claimed == StoredEpoch::Number(epoch))
    }
}

pub open spec fn startup_claimed_rule(same_operation: bool, stored: StoredEpoch, claimed: StoredEpoch, held: bool) -> bool {
    held <==> same_operation && startup_epoch_rule(stored, claimed, true)
}

#[verifier::prophetic]
pub open spec fn claimed_parents_rule<W, F: FnOnce(&W, &W) -> bool>(
    same_parents: bool, held: &W, claimed_worktree: &W, same: F, claimed: bool,
) -> bool {
    if claimed {
        same_parents && same.ensures((held, claimed_worktree), true)
    } else {
        !same_parents || same.ensures((held, claimed_worktree), false)
    }
}

#[verifier::prophetic]
pub open spec fn custody_step_rule<L, F: FnOnce(&L, &L) -> bool>(
    stored: &L, incumbent: Option<&L>, same: F, step: CustodyStep,
) -> bool {
    match incumbent {
        None => step is Keep,
        Some(incumbent) => match step {
            CustodyStep::Keep => false,
            CustodyStep::Renew => same.ensures((stored, incumbent), true),
            CustodyStep::Refuse => same.ensures((stored, incumbent), false),
        },
    }
}

pub open spec fn custody_commit_rule(held: bool, renews: bool, commits: bool) -> bool {
    commits <==> held && renews
}

#[verifier::prophetic]
pub open spec fn lease_confirmation_rule<F: FnOnce() -> bool>(
    stored: bool, owned: bool, served: F, confirmed: bool,
) -> bool {
    if confirmed {
        stored && (owned ==> served.ensures((), true))
    } else {
        !stored || owned && served.ensures((), false)
    }
}

#[verifier::prophetic]
pub open spec fn startup_postimage_rule<L, F: FnOnce(&L, &L) -> bool>(
    stored: &Postimage<'_, L>, expected: &Postimage<'_, L>, status: &str,
    times: Option<(i64, i64)>, same: F, confirmed: bool,
) -> bool {
    confirmed <==> {
        &&& status@ == "starting"@
        &&& times matches Some((until, now)) && now < until
        &&& stored.agent@ == expected.agent@
        &&& stored.owner@ == expected.owner@
        &&& stored.sandbox@ == expected.sandbox@
        &&& stored.workspace@ == expected.workspace@
        &&& stored.worktree@ == expected.worktree@
        &&& startup_epoch_rule(stored.epoch, expected.epoch, true)
        &&& same.ensures((stored.lease, expected.lease), true)
    }
}

}
