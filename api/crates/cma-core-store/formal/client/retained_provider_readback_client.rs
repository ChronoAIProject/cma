use cma_core_store::retained_provider_readback::rules::{
    provider_permit_matches, retained_provider_counters_match, revive_publication_matches,
    ExpectedProviderPermit, ExpectedRevivePublication, PermitAction, ProviderPermit,
    RevivePublication, StoredCounter,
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
        proof {
            reveal_strlit("operation");
            reveal_strlit("runtime");
            reveal_strlit("controller");
            reveal_strlit("version");
            reveal_strlit("");
        }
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

    pub fn check_revive_publication(
        observed: &RevivePublication<'_>,
        expected: &ExpectedRevivePublication<'_>,
    ) {
        proof {
            reveal_strlit("payload");
            reveal_strlit("runtime");
            reveal_strlit("previous-boot");
            reveal_strlit("replacement-boot");
            reveal_strlit("image");
            reveal_strlit("home");
        }
        let dispatch = RevivePublication {
            payload: "payload",
            runtime: "runtime",
            boot: "replacement-boot",
            generation: 9,
            image: Some("image"),
            home: "home",
        };
        let required = ExpectedRevivePublication {
            payload: "payload",
            runtime: "runtime",
            previous_boot: Some("previous-boot"),
            generation: 9,
            image: "image",
            home: Some("home"),
        };
        let accepted = revive_publication_matches(observed, expected);
        let replacement = revive_publication_matches(&dispatch, &required);
        let old_boot = revive_publication_matches(
            &dispatch,
            &ExpectedRevivePublication { previous_boot: Some("replacement-boot"), ..required },
        );
        let missing_home = revive_publication_matches(
            &dispatch,
            &ExpectedRevivePublication { home: None, ..required },
        );
        let ghost exact_authority = observed.payload@ == expected.payload@
            && observed.runtime@ == expected.runtime@
            && observed.generation == expected.generation
            && (observed.image matches Some(image) && image@ == expected.image@)
            && (expected.home matches Some(home) && home@ == observed.home@)
            && !(expected.previous_boot matches Some(boot) && boot@ == observed.boot@);
        assert(accepted == exact_authority && replacement && !old_boot && !missing_home); // checks revive_publication_rule as retained_revive_publication_authority with retained_provider_readback_client::check_revive_publication in retained_provider_readback::revive_publication_requires_the_exact_retained_dispatch
    }
}
