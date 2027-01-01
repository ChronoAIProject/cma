verus! {

pub open spec fn debt_is_settled_rule(status: OutboxStatus, settled: bool) -> bool {
    settled <==> status is Settled
}

pub open spec fn same_debt_kind_rule(stored: CompensationDebtKind, expected: CompensationDebtKind, same: bool) -> bool {
    same <==> stored == expected
}

pub open spec fn debt_reference_fence_rule(stored: u64, expected: u64, same: bool) -> bool {
    same <==> stored == expected
}

pub open spec fn same_plan_link(left: RetirementPlanLink<'_>, right: RetirementPlanLink<'_>) -> bool {
    left.operation@ == right.operation@ && left.fence == right.fence
}

pub open spec fn preemption_names_rule(
    stored_guard: RetirementPlanLink<'_>, guard: RetirementPlanLink<'_>,
    stored_retirement: RetirementPlanLink<'_>, retirement: RetirementPlanLink<'_>, exact: bool,
) -> bool {
    exact <==> same_plan_link(stored_guard, guard) && same_plan_link(stored_retirement, retirement)
}

pub open spec fn reserved_debt_rule(
    native: bool, stored: ReservedDebt<'_>, expected: ReservedDebt<'_>, proved: bool,
) -> bool {
    proved <==> {
        &&& !native
        &&& stored.kind == expected.kind
        &&& stored.fence == expected.fence
        &&& stored.sandbox@ == expected.sandbox@
        &&& stored.owner@ == expected.owner@
    }
}

pub open spec fn reservations_complete_rule(distinct: usize, first: u64, retire: u64, complete: bool) -> bool {
    complete <==> first + distinct == retire
}

pub open spec fn external_settlement_rule(settlement: &str, evidence: ExternalEvidence<'_>, valid: bool) -> bool {
    valid <==> match evidence {
        ExternalEvidence::Home(finality) => finality is Some && finality.unwrap().valid
            && finality.unwrap().evidence@ == settlement@,
        ExternalEvidence::Other { reservation, group } => !(reservation || group),
        ExternalEvidence::Unpayable => false,
    }
}

pub open spec fn undispatched_guard_settles_rule(
    kind: CompensationDebtKind, mint_guard: bool, recorded: bool, link: Option<RetirementPlanLink<'_>>,
    fence: u64, retirement: Option<RetirementPlanLink<'_>>, settled: bool,
) -> bool {
    settled <==> {
        &&& kind is CredentialRevoke && mint_guard && !recorded
        &&& link is Some ==> {
            &&& fence < link.unwrap().fence
            &&& retirement is Some ==> same_plan_link(link.unwrap(), retirement.unwrap())
        }
    }
}

pub open spec fn same_debt_resource(left: RetirementOriginIdentity<'_>, right: RetirementOriginIdentity<'_>) -> bool {
    &&& left.kind == right.kind
    &&& left.resource@ == right.resource@
    &&& left.owner@ == right.owner@
    &&& left.sandbox@ == right.sandbox@
}

pub open spec fn debt_successor_rule(
    link: RetirementPlanLink<'_>, destination: DebtDestination<'_>,
    retirement: Option<DebtDestination<'_>>, named: bool,
) -> bool {
    named <==> {
        &&& same_plan_link(destination.link, link)
        &&& retirement is Some ==> same_plan_link(retirement.unwrap().link, link)
            && same_debt_resource(retirement.unwrap().identity, destination.identity)
    }
}

pub open spec fn same_no_effect_claim(stored: NoEffectClaim<'_>, expected: NoEffectClaim<'_>) -> bool {
    &&& stored.evidence@ == expected.evidence@
    &&& stored.owner@ == expected.owner@
    &&& stored.sandbox@ == expected.sandbox@
    &&& same_plan_link(stored.link, expected.link)
}

pub open spec fn only_claim_of_kind(stored: Seq<NoEffectClaim<'_>>, kind: CompensationDebtKind, at: int) -> bool {
    &&& 0 <= at < stored.len() && stored[at].kind == kind
    &&& forall|i: int| 0 <= i < stored.len() && i != at ==> (#[trigger] stored[i]).kind != kind
}

pub open spec fn no_effect_proof_rule(
    stored: Seq<NoEffectClaim<'_>>, expected: NoEffectClaim<'_>, result: NoEffectProof,
) -> bool {
    let absent = forall|i: int| 0 <= i < stored.len() ==> (#[trigger] stored[i]).kind != expected.kind;
    let proved = exists|at: int| #[trigger] only_claim_of_kind(stored, expected.kind, at)
        && same_no_effect_claim(stored[at], expected);
    match result {
        NoEffectProof::Missing => absent,
        NoEffectProof::Proved => proved,
        NoEffectProof::Unresolved => !absent && !proved,
    }
}

}
