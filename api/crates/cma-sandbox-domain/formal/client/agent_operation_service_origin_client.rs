use cma_sandbox_domain::agent_operation::service_origin::{
    valid_operation_service_origin, ServiceOriginParts,
};
use vstd::prelude::*;

verus! {

pub fn check_service_origin(
    original: &str,
    scheme: &str,
    host: &str,
    username: &str,
    path: &str,
)
    requires
        scheme@ == "https"@,
        username@.len() == 0,
        path@ == "/"@,
        original@.len() == 0,
{
    let valid = valid_operation_service_origin(original, ServiceOriginParts {
        scheme, host: Some(host), username, password: None, path, query: None, fragment: None,
    });
    let query = valid_operation_service_origin(original, ServiceOriginParts {
        scheme, host: Some(host), username, password: None, path, query: Some(""), fragment: None,
    });
    assert(valid && !query); // checks operation_service_origin_rule with agent_operation_service_origin_client::check_service_origin in agent_operation_service_origin::service_origin_keeps_parsed_url_and_raw_spelling_rules
}

}
