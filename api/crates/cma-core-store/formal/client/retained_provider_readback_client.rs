use cma_core_store::retained_provider_readback::rules::{
    provider_permit_matches, retained_provider_counters_match, runtime_image_matches,
    ExpectedProviderPermit, PermitAction, ProviderPermit, StoredCounter,
};
use vstd::prelude::*;

verus! {
    pub fn check_retained_provider_counter_binding(
        attempt: StoredCounter,
        generation: StoredCounter,
        expected_attempt: u32,
        expected_generation: u64,
    ) {
        let accepted = retained_provider_counters_match(
            attempt, generation, expected_attempt, expected_generation,
        );
        let missing = retained_provider_counters_match(
            StoredCounter::Missing, StoredCounter::Signed(7), 0, 7,
        );
        let exact = retained_provider_counters_match(
            StoredCounter::Signed(2), StoredCounter::Signed(7), 2, 7,
        );
        let malformed = retained_provider_counters_match(
            StoredCounter::InvalidType, StoredCounter::Signed(7), 0, 7,
        );
        let negative = retained_provider_counters_match(
            StoredCounter::Signed(-1), StoredCounter::Signed(7), 0, 7,
        );
        let foreign_generation = retained_provider_counters_match(
            StoredCounter::Signed(2), StoredCounter::Signed(8), 2, 7,
        );
        assert((accepted ==> ((attempt is Missing && expected_attempt == 0) || (attempt matches StoredCounter::Signed(value) && value as int == expected_attempt as int)) && (generation matches StoredCounter::Signed(value) && value as int == expected_generation as int)) && missing && exact && !malformed && !negative && !foreign_generation); // checks retained_provider_counter_binding as retained_provider_readback_counters with retained_provider_readback_client::check_retained_provider_counter_binding in retained_provider_readback::retained_provider_readback_keeps_original_counter_shape
    }

    pub fn check_provider_permit_binding(
        permit: &ProviderPermit<'_>,
        expected: &ExpectedProviderPermit<'_>,
    ) {
        reveal_strlit("operation");
        reveal_strlit("runtime");
        reveal_strlit("controller");
        reveal_strlit("version");
        reveal_strlit("");
        let required = ExpectedProviderPermit {
            operation_id: "operation",
            action: PermitAction::Resume,
            runtime_id: "runtime",
            generation: Some(7),
            controller_uid: "controller",
        };
        let original = ProviderPermit {
            operation_id: "operation",
            action: PermitAction::Resume,
            runtime_id: "runtime",
            generation: 7,
            controller_uid: "controller",
            resource_version: "version",
        };
        let blank_version = ProviderPermit {
            operation_id: "operation",
            action: PermitAction::Resume,
            runtime_id: "runtime",
            generation: 7,
            controller_uid: "controller",
            resource_version: "",
        };
        let wrong_action = ProviderPermit {
            operation_id: "operation",
            action: PermitAction::Suspend,
            runtime_id: "runtime",
            generation: 7,
            controller_uid: "controller",
            resource_version: "version",
        };
        let accepted = provider_permit_matches(permit, expected);
        let exact = provider_permit_matches(&original, &required);
        let blank = provider_permit_matches(&blank_version, &required);
        let opposite = provider_permit_matches(&wrong_action, &required);
        assert((accepted ==> permit.operation_id@ == expected.operation_id@ && permit.action == expected.action && permit.runtime_id@ == expected.runtime_id@ && expected.generation == Some(permit.generation) && permit.controller_uid@ == expected.controller_uid@ && permit.resource_version@.len() > 0) && exact && !blank && !opposite); // checks provider_permit_binding as retained_provider_permit_binding with retained_provider_readback_client::check_provider_permit_binding in retained_provider_readback::retained_forward_permit_binds_provider_authority
    }

    pub fn check_stored_runtime_image_binding(stored: Option<&str>, expected: &str) {
        reveal_strlit("image-v1");
        reveal_strlit("image-v2");
        let accepted = runtime_image_matches(stored, expected);
        let exact = runtime_image_matches(Some("image-v1"), "image-v1");
        let different = runtime_image_matches(Some("image-v2"), "image-v1");
        let missing = runtime_image_matches(None, "image-v1");
        assert((accepted ==> stored matches Some(image) && image@ == expected@) && exact && !different && !missing); // checks stored_runtime_image_binding as retained_provider_runtime_image with retained_provider_readback_client::check_stored_runtime_image_binding in retained_provider_readback::retained_runtime_image_is_an_exact_bson_string
    }
}
