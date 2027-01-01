use cma_conversation_service::relay_public_access_policy::{
    relay_access_failure, relay_browser_matches, relay_browser_query, relay_browser_query_key, relay_browser_read,
    relay_file_purpose, relay_mutation_principal, relay_public_action, relay_public_entry,
    relay_public_refusal_code, relay_public_route, relay_public_route_is, relay_read_failure,
    relay_wrapped_access_failure, RelayAccessFailure, RelayAccessStoreFailure, RelayPublicAction,
    RelayPublicEntryRefusal, RelayPublicFailure, RelayPublicNonFile, RelayPublicOperation,
    RelayPublicRefusal, RelayPublicRoute, RelayReadFailure,
};
use cma_types::resource_access::{AccessError, AccessPurpose, MembershipError, ResourceCapability};
use vstd::prelude::*;

verus! {

pub fn check_relay_public_refusal_code() {
    let anonymous = relay_public_refusal_code(401);
    let forbidden = relay_public_refusal_code(403);
    let changed = relay_public_refusal_code(409);
    let unavailable = relay_public_refusal_code(503);
    assert(anonymous@ == "authentication_required"@ && forbidden@ == "resource_forbidden"@); // checks relay_public_refusal_code_rule with relay_public_access_policy_client::check_relay_public_refusal_code in relay_public_access_policy::preserves_the_literal_problem_code_for_each_status
    assert(changed@ == "resource_access_changed"@ && unavailable@ == "resource_access_unavailable"@);
}


pub fn check_relay_public_route() {
    proof {
        reveal_strlit("DELETE");
        reveal_strlit("HEAD");
        reveal_strlit("GET");
        reveal_strlit("POST");
        reveal_strlit("PATCH");
        reveal_strlit("PUT");
        reveal_strlit("files");
        reveal_strlit("browser/control");
        reveal_strlit("browser");
        reveal_strlit("models");
        reveal_strlit("skills");
        reveal_strlit("environment");
        reveal_strlit("files/tree");
        reveal_strlit("files/content");
        reveal_strlit("files/download");
        assert(relay_public_route_is("DELETE", Some("files"), RelayPublicRoute::Operation(RelayPublicOperation::Files(ResourceCapability::OperateAgent, true))));
        assert(relay_public_route_is("HEAD", Some("browser/control"), RelayPublicRoute::BrowserControlRead));
    }
    let file = relay_public_route("DELETE", Some("files"));
    let missing = relay_public_route("HEAD", None);
    let browser = relay_public_route("HEAD", Some("browser/control"));
    assert(file == Ok(RelayPublicRoute::Operation(RelayPublicOperation::Files(ResourceCapability::OperateAgent, true)))); // checks relay_public_route_rule with relay_public_access_policy_client::check_relay_public_route in relay_public_access_policy::keeps_the_exact_route_capability_and_refusal_order
    assert(missing == Err(RelayPublicRefusal::MissingAgentRoute));
    assert(browser == Ok(RelayPublicRoute::BrowserControlRead));
}

pub fn check_relay_browser_query_key() {
    proof { reveal_strlit("operation_id"); reveal_strlit("operation"); }
    let exact = relay_browser_query_key("operation_id");
    let ignored = relay_browser_query_key("operation");
    assert(exact && !ignored); // checks relay_browser_query_key_rule with relay_public_access_policy_client::check_relay_browser_query_key in relay_public_access_policy::keeps_the_exact_browser_read_authority
}

pub fn check_relay_browser_read() {
    let default = relay_browser_read(false);
    let operation = relay_browser_read(true);
    assert(default == RelayPublicOperation::Files(ResourceCapability::ViewHistory, false)); // checks relay_browser_read_rule with relay_public_access_policy_client::check_relay_browser_read in relay_public_access_policy::keeps_the_exact_browser_read_authority
    assert(operation == RelayPublicOperation::Files(ResourceCapability::ManageSharing, false));
}


pub fn check_relay_public_entry(port: u64, request: u32) {
    let unavailable = relay_public_entry::<u64, u32>(None, None);
    let missing = relay_public_entry::<u64, u32>(Some(port), None);
    let admitted = relay_public_entry(Some(port), Some(request));
    assert(unavailable == Err(RelayPublicEntryRefusal::Unavailable) && missing == Err(RelayPublicEntryRefusal::MissingRequester) && admitted == Ok((port, request))); // checks relay_public_entry_rule with relay_public_access_policy_client::check_relay_public_entry in relay_public_access_policy::keeps_the_exact_entry_and_unavailable_precedence
}


pub fn check_relay_browser_matches(observed: Option<bool>) {
    let absent = relay_browser_matches(None);
    let exact = relay_browser_matches(Some(true));
    let mismatch = relay_browser_matches(Some(false));
    assert(absent && exact && !mismatch); // checks relay_browser_matches_rule with relay_public_access_policy_client::check_relay_browser_matches in relay_public_access_policy::keeps_the_first_mismatched_browser_proof
    let actual = relay_browser_matches(observed);
    assert(actual <==> observed != Some(false));
}


pub fn check_relay_access_failure() {
    let gone = relay_access_failure(RelayAccessFailure::Store(RelayAccessStoreFailure::ShareRecipientUnavailable));
    let deleted = relay_access_failure(RelayAccessFailure::AccountDeletionInProgress);
    let standing = relay_access_failure(RelayAccessFailure::Membership(MembershipError::NotMember));
    assert(gone == RelayPublicFailure::Status(404) && deleted == RelayPublicFailure::AccountDeletionInProgress && standing == RelayPublicFailure::Status(403)); // checks relay_access_failure_rule with relay_public_access_policy_client::check_relay_access_failure in relay_public_access_policy::keeps_the_exact_access_error_http_families
}

pub fn check_relay_read_failure() {
    let access = relay_read_failure(RelayReadFailure::Access(RelayAccessFailure::Access(AccessError::NotFound)));
    let direct = relay_read_failure(RelayReadFailure::NotFound);
    let deleted = relay_read_failure(RelayReadFailure::Access(RelayAccessFailure::AccountDeletionInProgress));
    assert(access == RelayPublicFailure::Status(503) && direct == RelayPublicFailure::Status(404) && deleted == RelayPublicFailure::AccountDeletionInProgress); // checks relay_read_failure_rule with relay_public_access_policy_client::check_relay_read_failure in relay_public_access_policy::keeps_nested_and_direct_read_errors_distinct
}


pub fn check_relay_public_action(capability: ResourceCapability, mutation: bool) {
    let file = relay_public_action(RelayPublicOperation::Files(capability, mutation));
    let setting = relay_public_action(RelayPublicOperation::Settings);
    let attachment = relay_public_action(RelayPublicOperation::Attachment);
    assert(file == RelayPublicAction::Files(capability, mutation) && setting == RelayPublicAction::NonFile(RelayPublicNonFile::PreferencesOrSettings) && attachment == RelayPublicAction::NonFile(RelayPublicNonFile::Attachment)); // checks relay_public_action_rule with relay_public_access_policy_client::check_relay_public_action in relay_public_access_policy::keeps_the_original_file_and_non_file_action
}

pub fn check_relay_mutation_principal() {
    let permitted = relay_mutation_principal(Some(true));
    let refused = relay_mutation_principal(Some(false));
    let absent = relay_mutation_principal(None);
    assert(permitted && !refused && !absent); // checks relay_mutation_principal_rule with relay_public_access_policy_client::check_relay_mutation_principal in relay_public_access_policy::keeps_principal_and_mutation_time_boundaries
}

pub fn check_relay_file_purpose(time: u64) {
    let mutation = relay_file_purpose(Some(time));
    let read = relay_file_purpose::<u64>(None);
    assert((mutation matches AccessPurpose::Mutation { started_at } && started_at == time) && read is Read); // checks relay_file_purpose_rule with relay_public_access_policy_client::check_relay_file_purpose in relay_public_access_policy::keeps_principal_and_mutation_time_boundaries
}

pub fn check_relay_wrapped_access_failure() {
    let access = relay_wrapped_access_failure(Some(RelayAccessFailure::Access(AccessError::Forbidden)));
    let unavailable = relay_wrapped_access_failure(None);
    assert(access == RelayPublicFailure::Status(403) && unavailable == RelayPublicFailure::Status(503)); // checks relay_wrapped_access_failure_rule with relay_public_access_policy_client::check_relay_wrapped_access_failure in relay_public_access_policy::keeps_wrapped_access_failure_and_default_distinct
}

pub fn any_exact_browser_query_key_selects_manage_sharing() {
    let early = relay_browser_query(&["operation_id", "operation"]);
    let late = relay_browser_query(&["operation", "operation_id"]);
    let missing = relay_browser_query(&["operation", "Operation_ID"]);
    let empty = relay_browser_query(&[]);
    let detail = RelayPublicOperation::Files(ResourceCapability::ManageSharing, false);
    let history = RelayPublicOperation::Files(ResourceCapability::ViewHistory, false);
    proof { reveal_strlit("operation_id"); reveal_strlit("operation"); reveal_strlit("Operation_ID"); }
    assert(early == detail && late == detail && missing == history && empty == history); // checks relay_browser_query_rule with relay_public_access_policy_client::any_exact_browser_query_key_selects_manage_sharing in relay_public_access_policy::any_exact_browser_query_key_selects_manage_sharing
}

}
