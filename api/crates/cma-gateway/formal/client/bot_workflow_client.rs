use cma_gateway::bot_workflow::*;
use vstd::prelude::*;

verus! {
    fn job() {
        let create = bot_job_effect(Some(BotJob::Create));
        let delete = bot_job_effect(Some(BotJob::Delete));
        let disabled = bot_job_effect(Some(BotJob::Disable));
        let enabled = bot_job_effect(Some(BotJob::Enable));
        let empty = bot_job_effect(None);
        assert((create matches Some(JobEffect::Create)) && (delete matches Some(JobEffect::Cleanup)) && (disabled matches Some(JobEffect::Configure { enabled: false })) && (enabled matches Some(JobEffect::Configure { enabled: true })) && empty.is_none()); // checks bot_job_effect_rule with bot_workflow_client::job in bot_worker::rotation_recovers_lost_replies_without_revoking_retained_keys
    }

    fn slot() {
        let replacement = bot_credential_slot(true);
        let current = bot_credential_slot(false);
        assert(replacement is Replacement && current is Current); // checks bot_credential_slot_rule with bot_workflow_client::slot in bot_worker::minted_credentials_retain_the_first_expiring_key
    }

    fn fresh() {
        proof { reveal_strlit("admitted"); reveal_strlit("replacement_reset"); }
        let fresh = bot_rotation_fresh(Some("admitted"));
        let resumed = bot_rotation_fresh(Some("replacement_reset"));
        let absent = bot_rotation_fresh(None);
        assert(fresh && !resumed && !absent); // checks bot_rotation_fresh_rule with bot_workflow_client::fresh in bot_worker::rotation_recovers_lost_replies_without_revoking_retained_keys
    }

    fn deleted() {
        let deleted = bot_cleanup_deleted(Some(BotJob::Delete));
        let cleanup = bot_cleanup_deleted(Some(BotJob::Cleanup));
        assert(deleted && !cleanup); // checks bot_cleanup_deleted_rule with bot_workflow_client::deleted in bot_worker::cleanup_sends_discovered_then_missing_retained_route_keys
    }

    fn route_lookup() {
        let disabled = bot_disabled_route_lookup(BotDeliveryState::Disabled, None);
        let active = bot_disabled_route_lookup(BotDeliveryState::Other, None);
        let connected = bot_disabled_route_lookup(BotDeliveryState::Disabled, Some("connection"));
        assert((disabled matches Some(step) && step@ == "read_retained_route_key"@) && active.is_none() && connected.is_none()); // checks bot_disabled_route_lookup_rule with bot_workflow_client::route_lookup in bot_worker::scheduled_renewal_preserves_disabled_state_and_does_not_rotate_fresh_keys
    }

    fn route_key(value: &str) {
        let route = bot_cleanup_route_key(BotKeyPurpose::Route, value);
        let agent = bot_cleanup_route_key(BotKeyPurpose::Agent, value);
        assert((route matches Some(key) && key@ == value@) && agent.is_none()); // checks bot_cleanup_route_key_rule with bot_workflow_client::route_key in bot_worker::cleanup_sends_discovered_then_missing_retained_route_keys
    }

    fn confirmation() {
        let clean = bot_cleanup_confirmed(false, Some(0));
        let retained_key = bot_cleanup_confirmed(false, Some(1));
        let retained_channel = bot_cleanup_confirmed(true, None);
        assert(clean && !retained_key && !retained_channel); // checks bot_cleanup_confirmed_rule with bot_workflow_client::confirmation in bot_worker::cleanup_sends_discovered_then_missing_retained_route_keys
    }

    fn pending() {
        let pending = bot_run_start(true);
        let idle = bot_run_start(false);
        assert(pending is RunPending && idle is InspectExpiry); // checks bot_run_start_rule with bot_workflow_client::pending in bot_worker::scheduled_renewal_preserves_disabled_state_and_does_not_rotate_fresh_keys
    }

    fn relay() {
        let unconnected = bot_requires_relay(None);
        let connected = bot_requires_relay(Some("connection"));
        assert(unconnected && !connected); // checks bot_requires_relay_rule with bot_workflow_client::relay in bot_worker::minted_credentials_retain_the_first_expiring_key
    }
}
