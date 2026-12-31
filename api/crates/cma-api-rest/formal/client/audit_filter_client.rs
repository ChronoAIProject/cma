use cma_api_rest::audit_filter_rules::*;
use cma_types::{ActivityQuery,ActivityAction,ActivityChannel,ActivityResult};
use vstd::prelude::*;

verus! {

pub fn check_audit_filter(input: ActivityQuery) {
    let ghost expected_actor = input.actor;
    let ghost expected_request = input.requests_only;
    let result = audit_filter_query(input);
    assert(result.actor == expected_actor && result.requests_only == expected_request); // checks audit_filter_query_rule with audit_filter_client::check_audit_filter in audit_filter_keeps_exact_identity_and_scope
    assert(result.limit == 50 && result.cursor.is_none());
    let example = audit_filter_query(ActivityQuery {
        actor: None, action: Some(ActivityAction::Read), result: Some(ActivityResult::Refused), channel: Some(ActivityChannel::Cli),
        recorded_from: None, recorded_before: None, exclude_successful_reads: true,
        requests_only: true, limit: 7, cursor: Some(String::new()),
    });
    assert(example.actor.is_none() && example.action == Some(ActivityAction::Read) && example.result == Some(ActivityResult::Refused) && example.channel == Some(ActivityChannel::Cli));
    assert(example.requests_only && example.exclude_successful_reads && example.limit == 50 && example.cursor.is_none());
}

}
