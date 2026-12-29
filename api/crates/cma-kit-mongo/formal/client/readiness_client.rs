use cma_kit_mongo::readiness::{classify, Readiness};

verus! {

pub fn check_dependency_readiness(observation: Option<(u128, Option<u64>)>, limit: u128) {
    let result = classify(observation, limit);
    let ghost expected = match observation {
        None => Readiness::Pending,
        Some((age, _)) if age >= limit => Readiness::Stale,
        Some((_, Some(reason))) => Readiness::Failed(reason),
        Some((_, None)) => Readiness::Ready,
    };
    assert(result == expected); // checks readiness_result_rule with check_dependency_readiness in readiness::readiness_requires_a_fresh_successful_observation
}

}
