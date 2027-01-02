use cma_gateway::connection_receipts::{connection_validation, ConnectionIssue, SetupUrl, TargetUrl};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_connection_validation(reference_id: &str, status: &str, label: Option<&str>)
    requires
        cma_gateway::target_text::connection_reference_rule(reference_id, (), Ok(())),
        cma_gateway::connection_receipts::connection_receipt_text_rule(status, label, true),
{
    proof {
        reveal_strlit("");
        reveal_strlit("..");
        reveal_strlit("https");
        assert(!cma_gateway::connection_receipts::connection_receipt_text_rule("", None, true));
    }
    let reference = connection_validation("..", "ready", None, None, None);
    assert(reference == Err(ConnectionIssue::Reference)); // checks connection_validation_rule as connection_validation with connection_validation_client::check_connection_validation in connection_inventory::connection_receipt_binds_the_request_and_confines_setup_urls
    let text = connection_validation(reference_id, "", None, Some(Err(())), None);
    assert(text == Err(ConnectionIssue::Text)); // checks connection_validation_rule as connection_invalid_text with connection_validation_client::check_connection_validation in connection_inventory::connection_receipt_binds_the_request_and_confines_setup_urls definition of rules::connection_receipts::connection_validation
    let setup_parse = connection_validation(reference_id, status, label, Some(Err(())), None);
    assert(setup_parse == Err(ConnectionIssue::SetupParse)); // checks connection_validation_rule as connection_setup_parse with connection_validation_client::check_connection_validation in connection_inventory::connection_receipt_binds_the_request_and_confines_setup_urls definition of rules::connection_receipts::connection_validation
    let setup = SetupUrl {
        original: "https://other.example/", canonical: "https://other.example/", prefixes: &[],
        username: "", has_password: false, has_query: false, has_fragment: false,
    };
    let setup_policy = connection_validation(reference_id, status, label, Some(Ok(setup)), Some(Err(())));
    assert(setup_policy == Err(ConnectionIssue::SetupPolicy)); // checks connection_validation_rule as connection_setup_policy with connection_validation_client::check_connection_validation in connection_inventory::connection_receipt_binds_the_request_and_confines_setup_urls definition of rules::connection_receipts::connection_validation
    let target_parse = connection_validation(reference_id, status, label, None, Some(Err(())));
    assert(target_parse == Err(ConnectionIssue::TargetParse)); // checks connection_validation_rule as connection_target_parse with connection_validation_client::check_connection_validation in connection_inventory::connection_receipt_binds_the_request_and_confines_setup_urls definition of rules::connection_receipts::connection_validation
    let target = TargetUrl { scheme: "https", username: "", has_password: true };
    let target_policy = connection_validation(reference_id, status, label, None, Some(Ok(target)));
    assert(target_policy == Err(ConnectionIssue::TargetPolicy)); // checks connection_validation_rule as connection_target_policy with connection_validation_client::check_connection_validation in connection_inventory::connection_receipt_binds_the_request_and_confines_setup_urls definition of rules::connection_receipts::connection_validation
    let bare = connection_validation(reference_id, status, label, None, None);
    let target = TargetUrl { scheme: "https", username: "", has_password: false };
    let allowed = connection_validation(reference_id, status, label, None, Some(Ok(target)));
    let both = connection_validation("..", "", None, Some(Err(())), Some(Err(())));
    assert(bare == Ok(()));
    assert(allowed == Ok(()));
    assert(both == Err(ConnectionIssue::Reference));
}

}
