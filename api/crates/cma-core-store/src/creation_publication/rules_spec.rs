verus! {

/// The bytes of `claim:`.
pub open spec fn claim_word(token: Seq<u8>) -> bool {
    &&& token.len() >= 6
    &&& (token[0], token[1], token[2]) == (99u8, 108u8, 97u8)
    &&& (token[3], token[4], token[5]) == (105u8, 109u8, 58u8)
}

pub open spec fn claim_split_rule(token: Seq<u8>, split: Option<usize>) -> bool {
    match split {
        Some(at) => {
            &&& claim_word(token)
            &&& 6 <= at < token.len()
            &&& token[at as int] == 58
            &&& forall |i: int| at < i < token.len() ==> #[trigger] token[i] != 58
        },
        None => claim_word(token) ==> forall |i: int| 6 <= i < token.len() ==> #[trigger] token[i] != 58,
    }
}

pub open spec fn claimed_fence_rule(holder: &str, fence: Option<i64>, claimed: Option<i64>) -> bool {
    &&& (claimed is Some) <==> (holder@.len() != 0 && fence is Some && fence->0 > 0)
    &&& claimed is Some ==> claimed == fence
}

pub open spec fn live_claim_plan_rule(claim: Option<(&str, i64)>, plan: Option<LiveClaim>) -> bool {
    &&& (plan is Some) <==> (claim is Some)
    &&& plan matches Some(live) ==> {
        &&& claim == Some((live.holder, live.fence))
        &&& live.status@ == "running"@
        &&& (live.fence_types.0@, live.fence_types.1@) == ("int"@, "long"@)
        &&& live.expiry_type@ == "date"@
        &&& live.clock@ == "$$NOW"@
    }
}

pub open spec fn claim_proceeds_rule(
    named: Option<u64>, seen: ClaimSeen, claim: Result<u64, TransitionOutcome>,
) -> bool {
    match claim {
        Ok(fence) => {
            &&& named == Some(fence)
            &&& seen is Token || seen == ClaimSeen::Fence(FenceCheck::Current) || seen == ClaimSeen::Seal(1)
        },
        Err(denied) => {
            &&& named is None || !(seen is Token || seen == ClaimSeen::Fence(FenceCheck::Current) || seen == ClaimSeen::Seal(1))
            &&& denied is StaleFence <==> named is Some && seen == ClaimSeen::Fence(FenceCheck::StaleFence)
            &&& denied is StaleFence || denied is Superseded
        },
    }
}

pub open spec fn commits_outcome_rule(outcome: TransitionOutcome, commit: bool) -> bool {
    commit <==> outcome is Applied
}

pub open spec fn confirmed_commit_rule<E>(resolution: CommitResolution<E>, confirmed: Result<(), E>) -> bool {
    match resolution {
        CommitResolution::Committed => confirmed is Ok,
        CommitResolution::Retry(error) => confirmed == Err::<(), E>(error),
        CommitResolution::Unknown(error) => confirmed == Err::<(), E>(error),
        CommitResolution::Failed(error) => confirmed == Err::<(), E>(error),
    }
}

/// Whether the lease belongs to the operation that the Sandbox comes from.
pub open spec fn own_lease(origin: PublishedOrigin, lease: Option<(&str, &str)>) -> bool {
    &&& lease is Some
    &&& origin matches PublishedOrigin::Lifecycle(operation) && operation@ == (lease->0).0@
}

pub open spec fn publication_route_rule<F>(
    fence: Option<F>, origin: PublishedOrigin, lease: Option<(&str, &str)>, route: PublicationRoute<F>,
) -> bool {
    match route {
        PublicationRoute::Nothing => fence is None,
        PublicationRoute::Direct(own) => fence == Some(own) && origin is Manual && lease is None,
        PublicationRoute::Linked { fence: own, id, token } => {
            &&& fence == Some(own)
            &&& own_lease(origin, lease)
            &&& lease == Some((id, token))
        },
        PublicationRoute::Refused => {
            &&& fence is Some
            &&& !(origin is Manual && lease is None)
            &&& !own_lease(origin, lease)
        },
    }
}

pub open spec fn settlement_attempt_rule(attempt: u32, more: bool) -> bool {
    more <==> attempt < 4
}

pub open spec fn settlement_step_rule<W, E>(end: SettlementEnd<W, E>, step: SettlementStep<W, E>) -> bool {
    match end {
        SettlementEnd::NotSettled => step is NotSettled,
        SettlementEnd::Failed { transient, error } => if transient == Some(true) {
            step is Again
        } else {
            step == SettlementStep::<W, E>::Refused(error)
        },
        SettlementEnd::Sent(CommitResolution::Committed) => step is Settled,
        SettlementEnd::Sent(CommitResolution::Retry(_)) => step is Again,
        SettlementEnd::Sent(CommitResolution::Unknown(error)) => step == SettlementStep::<W, E>::Unacknowledged(error),
        SettlementEnd::Sent(CommitResolution::Failed(error)) => step == SettlementStep::<W, E>::Unavailable(error),
    }
}

}
