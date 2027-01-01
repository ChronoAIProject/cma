use cma_runtime_wire::runtime_status::home_identity_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn recorded_contract_matches(recorded: Option<&str>, observed: &str) -> bool {
    recorded is None || (recorded is Some && recorded->0@ == observed@)
}
pub open spec fn retained_request_route_rule(
    recorded: Option<&str>, observed_contract: &str, current_contract: &str,
    digest: Option<&str>, expected: &str, route: RetainedRoute,
) -> bool {
    let current = (observed_contract@ == "3"@ || observed_contract@ == current_contract@)
        && recorded_contract_matches(recorded,observed_contract);
    let exact = current && digest is Some && digest->0@ == expected@;
    let observe = current && digest is None;
    let historical = recorded is None || (recorded is Some && recorded->0@ == "3"@);
    &&& (route == RetainedRoute::ObserveDigest <==> observe)
    &&& (route == RetainedRoute::Exact <==> exact)
    &&& (route == RetainedRoute::Historical <==> !observe && !exact && historical)
    &&& (route == RetainedRoute::Refused <==> !observe && !exact && !historical)
}
pub open spec fn optional_generation_equal(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => left@ == right@,
        _ => false,
    }
}
pub open spec fn retained_upgrade_ready_rule(
    previous: u64, next: u64, volume_count: usize, home: Option<&str>,
    environment_generation: Option<&str>, metadata_generation: Option<&str>, valid: bool,
) -> bool {
    valid <==> (next > previous && volume_count > 0
        && home is Some && home_identity_rule(home->0.spec_bytes())
        && optional_generation_equal(environment_generation, metadata_generation))
}
pub open spec fn released_image_to_apply_rule(recorded: Option<&str>, released: Option<&str>, chosen: Option<&str>) -> bool {
    chosen == if recorded is Some { None } else { released }
}
pub open spec fn historical_policy_order_rule(result: [Option<&'static str>; 3]) -> bool {
    &&& result@[0] is None
    &&& result@[1] is Some && result@[1]->0@ == "false"@
    &&& result@[2] is Some && result@[2]->0@ == "true"@
}

pub open spec fn retained_journal_home_rule(policy: Option<bool>, home: Option<(JournalHomeMode, bool)>, allowed: bool) -> bool {
    allowed <==> policy is None || match home {
        Some((mode, authority)) => mode != JournalHomeMode::LegacySnapshot && authority,
        None => false,
    }
}

pub open spec fn retained_policy_capability_rule<T>(capability: Option<T>, result: Result<T, ()>) -> bool {
    result == match capability {
        Some(capability) => Ok(capability),
        None => Err(()),
    }
}

pub open spec fn retained_predecessor_selection_rule(
    recorded: Option<&str>, observed_contract: &str, current_contract: &str, expected: &str,
    facts: RetainedPredecessorFacts<'_>, plan: RetainedPredecessorPlan,
) -> bool {
    use RetainedPredecessorFacts::*;
    use RetainedPredecessorPlan::*;
    match facts {
        Current(actual) => match plan {
            ReadCurrentDigest => retained_request_route_rule(recorded, observed_contract, current_contract, actual, expected, RetainedRoute::ObserveDigest),
            ReturnCurrent => retained_request_route_rule(recorded, observed_contract, current_contract, actual, expected, RetainedRoute::Exact),
            BeginHistory => retained_request_route_rule(recorded, observed_contract, current_contract, actual, expected, RetainedRoute::Historical),
            Refuse => retained_request_route_rule(recorded, observed_contract, current_contract, actual, expected, RetainedRoute::Refused),
            _ => false,
        },
        Historical { index, digest } => plan == if index >= 3 {
            Refuse
        } else if digest@ == expected@ {
            ReturnHistorical
        } else if index < 2 {
            ContinueHistory
        } else {
            Refuse
        },
    }
}

pub open spec fn retained_successor_admission_rule(
    previous: u64, next: u64, volume_count: usize, home: Option<&str>,
    environment_generation: Option<&str>, metadata_generation: Option<&str>,
    expected: &str, observed: Option<&str>, plan: RetainedSuccessorPlan,
) -> bool {
    use RetainedSuccessorPlan::*;
    let ready = retained_upgrade_ready_rule(previous, next, volume_count, home, environment_generation, metadata_generation, true);
    plan == if !ready { RefuseGenerationOrHome } else {
        match observed {
            None => ReadFingerprint,
            Some(observed) => if observed@ == expected@ { Render } else { RefuseFingerprint },
        }
    }
}

pub open spec fn retained_successor_fields_rule(
    image_uri: &str, image_identity: &str, generation: &str, contract: &str, fields: RetainedSuccessorFields<'_>,
) -> bool {
    fields.image_uri == image_uri && fields.image_identity == image_identity
        && fields.generation == generation && fields.contract == contract
}
}
