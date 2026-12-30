verus! {

pub open spec fn matches_observed_text(actual: Option<&str>, retained: &str) -> bool {
    actual.is_some() && actual->Some_0@ == retained@
}

pub open spec fn retirement_definition_rule(
    observed: &ObservedRetirementDefinition<'_>,
    retained: &RetirementDefinition<'_>,
    result: Result<(), RetirementDefinitionRefusal>,
) -> bool {
    let deployment = matches_observed_text(observed.namespace, retained.namespace)
        && matches_observed_text(observed.deployment, retained.deployment);
    let binding = match retained.uid {
        Some(uid) => matches_observed_text(observed.uid, uid),
        None => true,
    };
    let definition = matches_observed_text(observed.kind, retained.kind)
        && matches_observed_text(observed.config_digest, retained.config_digest);
    &&& (result == Err(RetirementDefinitionRefusal::ForeignDeployment)) == !deployment
    &&& (result == Err(RetirementDefinitionRefusal::BindingUidMismatch)) == (deployment && !binding)
    &&& (result == Err(RetirementDefinitionRefusal::ChangedDefinition)) == (deployment && binding && !definition)
    &&& (result == Ok(())) == (deployment && binding && definition)
}

pub open spec fn aborted_claim_matches_rule(
    namespace: Option<&str>, deployment: Option<&str>, claim_key: Option<&str>,
    expected_namespace: &str, expected_deployment: &str, expected_claim_key: &str,
) -> bool {
    matches_observed_text(namespace, expected_namespace)
        && matches_observed_text(deployment, expected_deployment)
        && matches_observed_text(claim_key, expected_claim_key)
}

pub open spec fn different_claim_controller_rule(
    version: &str, kind: &str, controller: Option<bool>, observed_uid: &str, claim_uid: &str,
) -> bool {
    (version@, kind@, controller) == (NATIVE_POOL_API_VERSION@, "SandboxClaim"@, Some(true))
        && observed_uid@.len() > 0 && observed_uid@ != claim_uid@
}

}
