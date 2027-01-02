verus! {

pub open spec fn awaited_cold_pool_rule<C>(active: bool, cold_pools: Option<C>, awaited: Option<C>) -> bool {
    awaited == if active { None } else { cold_pools }
}

pub open spec fn awaits_first_default_rule(release: Option<Option<&str>>, waits: bool) -> bool {
    !waits <==> (release matches Some(active) && active is Some)
}

pub open spec fn absent_pool_rule<C>(
    staged: Option<StagedDefault>, cold_pools: Option<C>, next_generation: u64, route: AbsentPoolRoute<C>,
) -> bool {
    let default_comes = staged matches Some(staged) && staged.same_shape && staged.same_pod_policy;
    &&& route is AwaitDefault <==> default_comes
    &&& route matches AbsentPoolRoute::CreateCold(cold) ==> cold_pools == Some(cold)
    &&& route is CreateCold <==> !default_comes && cold_pools is Some
    &&& route is AwaitReplacement <==> !default_comes && cold_pools is None && next_generation > 0
}

pub open spec fn claim_refusal_rule(
    failure: StoreFailure, attempt: usize, attempts: usize, refusal: ClaimRefusal,
) -> bool {
    match failure {
        StoreFailure::NotWritable(status) => if attempt + 1 < attempts {
            refusal is Reroute
        } else {
            refusal == ClaimRefusal::NotWritable(status)
        },
        StoreFailure::CustodyLost => refusal is CustodyLost,
        StoreFailure::Invalid(reason) => refusal == ClaimRefusal::Permanent(reason),
        StoreFailure::Other => refusal is Retry,
    }
}

pub open spec fn failed_adoption_rule(
    failure: AdoptionFailure<'_>, exhausted: &str, refused: &str, end: FailedAdoption<'_>,
) -> bool {
    match failure {
        AdoptionFailure::IdentityConflict(detail) => end == FailedAdoption::CleanUp(detail),
        AdoptionFailure::Rejected(detail) => if detail@ == exhausted@ || detail@ == refused@ {
            end == FailedAdoption::CleanUp(detail)
        } else {
            end is KeepClaim
        },
        AdoptionFailure::Other => end is KeepClaim,
    }
}

pub open spec fn failed_detach_rule(failure: StoreFailure, cleans: bool) -> bool {
    cleans <==> failure is CustodyLost
}

pub open spec fn cold_refusal_rule(failure: StoreFailure, refusal: ColdRefusal) -> bool {
    &&& refusal is NextGeneration <==> failure is NotWritable
    &&& refusal matches ColdRefusal::Permanent(reason) ==> failure == StoreFailure::Invalid(reason)
    &&& failure is Invalid ==> refusal is Permanent
}

pub open spec fn pool_hit_label_rule(ready_replicas: u32, mode: WarmPoolMode, awaited: bool, label: &str) -> bool {
    label@ == if mode is OnDemandCold && awaited {
        "cold_pool_created"@
    } else if ready_replicas > 0 {
        "warm_hit"@
    } else if mode is OnDemandCold {
        "cold_pool_hit"@
    } else {
        "warm_empty_cold_create"@
    }
}

}
