use cma_types::authz::{bit_for, fits_grant_buffer, grant_mask, granted, grant_values, granted_set, seen_capability, select_grant, values_for_mask, Authorization, GrantValues, ALL};
use cma_types::Capability::{self, *};
use vstd::prelude::*;

verus! {
    pub fn check_authorization_none() {
        let authorization = Authorization::none();
        assert(granted_set(&authorization) == Set::<Capability>::empty()); // checks grants_nothing with authorization_projection_client::check_authorization_none in checks::basics::capabilities_are_ordered_and_independent
    }

    pub fn check_authorization_grant_fold(input: [Capability; 4], query: Capability) {
        let mask = grant_mask(input.into_iter());
        let membership = granted(mask, query);
        let empty = grant_mask([].into_iter());
        let mixed = grant_mask([UseBindingConversations, UseOwnSandboxes, UseOwnSandboxes].into_iter());
        let first = granted(mixed, UseOwnSandboxes);
        let last = granted(mixed, UseBindingConversations);
        let absent = granted(mixed, ConfigurePlatform);
        let present_in_empty = granted(empty, UseOwnSandboxes);
        assert(membership == input@.contains(query) && first && last && !absent && !present_in_empty); // checks mask_for_iterator as authorization_grant_fold with authorization_projection_client::check_authorization_grant_fold in checks::basics::authorization_accepts_long_iterators_and_preserves_exact_membership
    }

    pub fn check_authorization_occupied_prefix() {
        let empty = values_for_mask(0);
        let mixed = values_for_mask(65_539);
        let empty = empty.as_slice();
        let mixed = mixed.as_slice();
        proof {
            let declaration = seq![
                CreateSandbox, UseOwnSandboxes, DeleteOwnSandbox, ManageOwnProfiles,
                ManageOwnBots, PublishTriggers, LaunchTriggers, ReadAllSandboxes,
                ControlAnySandbox, ReadRuntimeInventory, ReadEventLog, ReadActivityLog,
                ReadUserDirectory, ConfigurePlatform, ManageGatewayRecords,
                ManageProviderBindings, UseBindingConversations,
            ];
            assert(ALL@ =~= declaration);

            let none = select_grant(0);
            assert forall|cap: Capability| !(#[trigger] none(cap)) by {
                let bit = bit_for(cap);
                assert((0u32 & bit) == 0) by(bit_vector);
            }
            declaration.lemma_all_neg_filter_empty(none);

            let picked = select_grant(65_539);
            assert((65_539u32 & 1u32) != 0 && (65_539u32 & 2u32) != 0
                && (65_539u32 & 65_536u32) != 0 && (65_539u32 & 8192u32) == 0) by(bit_vector);
            assert(declaration[0] == CreateSandbox && picked(CreateSandbox));
            assert(declaration[1] == UseOwnSandboxes && picked(UseOwnSandboxes));
            assert(declaration[16] == UseBindingConversations && picked(UseBindingConversations));
            declaration.lemma_filter_contains(picked, 0);
            declaration.lemma_filter_contains(picked, 1);
            declaration.lemma_filter_contains(picked, 16);
            assert(!picked(ConfigurePlatform));
            if declaration.filter(picked).contains(ConfigurePlatform) {
                let i = choose|i: int| 0 <= i < declaration.filter(picked).len()
                    && declaration.filter(picked)[i] == ConfigurePlatform;
                declaration.lemma_filter_pred(picked, i);
            }
        }
        let ghost prefix = mixed@;
        assert(empty@.len() == 0 && prefix.contains(CreateSandbox) && prefix.contains(UseOwnSandboxes) // checks ordered_grant_values as authorization_occupied_prefix with authorization_projection_client::check_authorization_occupied_prefix in checks::basics::authorization_accepts_long_iterators_and_preserves_exact_membership
            && prefix.contains(UseBindingConversations) && !prefix.contains(ConfigurePlatform));
    }
    pub fn check_grant_slice_projection() {
        let empty = values_for_mask(0);
        let singleton = values_for_mask(1);
        let none = empty.as_slice();
        let one = singleton.as_slice();
        proof {
            let all = seq![
                CreateSandbox, UseOwnSandboxes, DeleteOwnSandbox, ManageOwnProfiles,
                ManageOwnBots, PublishTriggers, LaunchTriggers, ReadAllSandboxes,
                ControlAnySandbox, ReadRuntimeInventory, ReadEventLog, ReadActivityLog,
                ReadUserDirectory, ConfigurePlatform, ManageGatewayRecords,
                ManageProviderBindings, UseBindingConversations,
            ];
            assert(ALL@ =~= all);
            let empty_mask = select_grant(0);
            assert forall|cap: Capability| !(#[trigger] empty_mask(cap)) by {
                let bit = bit_for(cap);
                assert((0u32 & bit) == 0) by(bit_vector);
            }
            all.lemma_all_neg_filter_empty(empty_mask);
            let create = select_grant(1);
            assert((1u32 & 1u32) != 0) by(bit_vector);
            assert(all[0] == CreateSandbox && create(CreateSandbox));
            all.lemma_filter_contains(create, 0);
        }
        assert(none@.len() == 0 && one@.contains(CreateSandbox)); // checks grant_slice_rule as authorization_grant_slice with authorization_projection_client::check_grant_slice_projection in checks::basics::authorization_accepts_long_iterators_and_preserves_exact_membership
    }

    pub fn check_complete_grant_projection() {
        let input = [UseBindingConversations, UseOwnSandboxes, UseOwnSandboxes];
        let projected = grant_values(input.into_iter());
        let result = projected.as_slice();
        proof {
            let selected = seen_capability(input@);
            assert(!(selected(CreateSandbox)));
            if result@.contains(CreateSandbox) {
                let i = choose|i: int| 0 <= i < result@.len() && result@[i] == CreateSandbox;
                ALL@.lemma_filter_pred(selected, i);
            }
            assert(ALL@[1] == UseOwnSandboxes && selected(UseOwnSandboxes));
            ALL@.lemma_filter_contains(selected, 1);
            assert(ALL@[16] == UseBindingConversations && selected(UseBindingConversations));
            ALL@.lemma_filter_contains(selected, 16);
        }
        assert(result@.contains(UseOwnSandboxes) && result@.contains(UseBindingConversations) && !result@.contains(CreateSandbox)); // checks capability_projection as authorization_complete_projection with authorization_projection_client::check_complete_grant_projection in checks::basics::authorization_accepts_long_iterators_and_preserves_exact_membership
    }

    pub fn check_owned_grant_prefix(values: GrantValues)
        requires fits_grant_buffer(&values),
    {
        let borrowed = values.as_slice();
        let ghost expected = borrowed@;
        let (buffer, used) = values.into_prefix_parts();
        let empty = values_for_mask(0);
        let singleton = values_for_mask(1);
        let start = singleton.as_slice();
        let ghost selected = start@;
        let (single, length) = singleton.into_prefix_parts();
        let (_, no_grants) = empty.into_prefix_parts();
        proof {
            let empty_mask = select_grant(0);
            assert forall|cap: Capability| !(#[trigger] empty_mask(cap)) by {
                let bit = bit_for(cap);
                assert((0u32 & bit) == 0) by(bit_vector);
            }
            ALL@.lemma_all_neg_filter_empty(empty_mask);
            let selected = select_grant(1);
            assert((1u32 & 1u32) != 0) by(bit_vector);
            assert(ALL@[0] == CreateSandbox);
            assert(selected(CreateSandbox));
            ALL@.lemma_filter_contains(selected, 0);
        }
        assert(used == expected.len() && buffer@.take(used as int) == expected && no_grants == 0 && single@.take(length as int) == selected && selected.contains(CreateSandbox)); // checks grant_owned_prefix_rule as authorization_owned_grant_prefix with authorization_projection_client::check_owned_grant_prefix in checks::basics::authorization_iter_preserves_the_order_and_exact_length
    }
}
