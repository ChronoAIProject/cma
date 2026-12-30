verus! {

pub open spec fn provider_observation_identity_rule(
    observed: ProviderIdentityEvidence, expected: ProviderIdentityEvidence, result: bool,
) -> bool {
    let actual = (observed.sandbox@, observed.generation, observed.image@,
        observed.fingerprint@, observed.contract@);
    let retained = (expected.sandbox@, expected.generation, expected.image@,
        expected.fingerprint@, expected.contract@);
    result <==> actual == retained
}

}
