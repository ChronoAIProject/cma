verus! {

pub open spec fn title_holder_rule(blank: bool, bytes: usize, allowed: bool) -> bool {
    allowed <==> !(blank || 256 < bytes)
}

pub open spec fn title_claim_clock_rule(custody: bool, effect: Effect, server: bool) -> bool {
    server <==> (effect is Legacy ==> custody)
}

pub open spec fn title_claim_end_rule(start: i64, duration: u128, end: Option<i64>) -> bool {
    match end {
        Some(end) => end as int == start as int + duration as int,
        None => (i64::MAX as int) < duration as int || (i64::MAX as int) < start as int + duration as int,
    }
}

pub open spec fn title_admission_rule(status: AgentStatus, stored: Option<Source>, effect: Effect, admission: TitleAdmission) -> bool {
    let open = !(status is Deleted) && (stored is Some ==> stored->0 is Fallback && !(effect is Unresolved));
    match admission {
        TitleAdmission::Settled => !open,
        TitleAdmission::ReadTranscript => open && !(effect is Accepted),
        TitleAdmission::Admitted => open && effect is Accepted,
    }
}

pub open spec fn title_lease_hold_rule(expires: i64, same_request: bool, now: i64, hold: TitleLeaseHold) -> bool {
    match hold {
        TitleLeaseHold::Free => expires as int <= now as int,
        TitleLeaseHold::SameRequest => (now as int) < expires as int && same_request,
        TitleLeaseHold::OtherRequest => (now as int) < expires as int && !same_request,
    }
}

pub open spec fn title_claim_plan_rule(effect: Effect, due: bool, attempts: u32, maximum: u32, plan: Option<TitleClaimPlan>) -> bool {
    let fallback = effect is Unresolved || (!(effect is Accepted) && maximum <= attempts);
    match plan {
        None => !due && !(effect is Accepted),
        Some(plan) => {
            &&& effect is Accepted || due
            &&& plan.mode is FallbackOnly <==> fallback
            &&& plan.attempts as int == if effect is Accepted || fallback { attempts as int } else { attempts + 1 }
        },
    }
}

pub open spec fn title_custody_start_rule(custody: bool, effect: Effect, attempted: bool, start: TitleCustodyStart) -> bool {
    match start {
        TitleCustodyStart::Unchanged => custody ==> !(effect is Legacy),
        TitleCustodyStart::Ready => custody && effect is Legacy && !attempted,
        TitleCustodyStart::Unresolved => custody && effect is Legacy && attempted,
    }
}

pub open spec fn generation_runs(generation: Option<u64>) -> bool {
    generation is Some && generation->0 != 0
}

pub open spec fn title_parentage_rule(facts: TitleParentFacts, parentage: TitleParentage) -> bool {
    let bound = {
        &&& !(facts.agent_status is Deleted) && facts.parent_status is Active
        &&& facts.agent_sandbox@ == facts.parent@
        &&& facts.agent_owner@ == facts.parent_owner@
        &&& generation_runs(facts.agent_generation) && generation_runs(facts.parent_generation)
    };
    match parentage {
        TitleParentage::Refused => !bound,
        TitleParentage::Corrupt => bound && (facts.agent_generation->0 > i64::MAX || facts.parent_generation->0 > i64::MAX),
        TitleParentage::Bound { agent_generation, parent_generation } => {
            &&& bound
            &&& agent_generation as int == facts.agent_generation->0 as int
            &&& parent_generation as int == facts.parent_generation->0 as int
        },
    }
}

pub open spec fn title_parent_fence_rule(fence: StoredParentFence, valid: bool) -> bool {
    valid <==> match fence {
        StoredParentFence::NoLease => true,
        StoredParentFence::Int32(fence) => 1 <= fence as int,
        StoredParentFence::Int64(fence) => 1 <= fence as int,
        StoredParentFence::Malformed => false,
    }
}

pub open spec fn title_filter_coordinate_rule(value: u64, searched: i64) -> bool {
    searched as int == if value as int <= i64::MAX as int { value as int } else { i64::MIN as int }
}

pub open spec fn title_claim_confirmed_rule(held: bool, transcript: Option<bool>, confirmed: bool) -> bool {
    confirmed <==> held && transcript == Some(true)
}

}
