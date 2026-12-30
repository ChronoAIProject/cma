verus! {
    pub open spec fn retained_provider_counter_binding(
        attempt: StoredCounter,
        generation: StoredCounter,
        expected_attempt: u32,
        expected_generation: u64,
        accepted: bool,
    ) -> bool {
        let attempt_matches = (attempt is Missing && expected_attempt == 0)
            || (attempt matches StoredCounter::Signed(value)
                && value as int == expected_attempt as int);
        let generation_matches = generation matches StoredCounter::Signed(value)
            && value as int == expected_generation as int;
        accepted == (attempt_matches && generation_matches)
    }

    pub open spec fn provider_permit_binding(
        permit: &ProviderPermit<'_>,
        expected: &ExpectedProviderPermit<'_>,
        accepted: bool,
    ) -> bool {
        let retained_identity = (permit.operation_id@, permit.runtime_id@, permit.controller_uid@);
        let expected_identity = (expected.operation_id@, expected.runtime_id@, expected.controller_uid@);
        accepted == (retained_identity == expected_identity && permit.action == expected.action
            && expected.generation == Some(permit.generation) && permit.resource_version@.len() > 0)
    }

    pub open spec fn revive_publication_rule(
        observed: &RevivePublication<'_>,
        expected: &ExpectedRevivePublication<'_>,
        accepted: bool,
    ) -> bool {
        let observations = (observed.payload@, observed.runtime@, observed.generation);
        let request = (expected.payload@, expected.runtime@, expected.generation);
        let original_image = observed.image matches Some(image) && image@ == expected.image@;
        let retained_home = expected.home matches Some(home) && home@ == observed.home@;
        let repeats_boot = expected.previous_boot matches Some(boot) && boot@ == observed.boot@;
        accepted == (observations == request && original_image && retained_home && !repeats_boot)
    }
}
