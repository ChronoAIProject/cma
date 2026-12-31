use cma_sandbox_domain::SandboxModelError;
use cma_sandbox_domain::agent_operation::service_origin::{
    refresh_origin_parse_input, valid_observed_service_origin, ObservedServiceOrigin,
    valid_operation_service_origin, ServiceOriginParts,
};
use vstd::prelude::*;
use vstd::utf8::encode_utf8;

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

pub fn check_refresh_origin_parse_input(revision: u64, original: Option<&str>) {
    let selected = refresh_origin_parse_input(revision, original);
    let ghost exact = if revision == 0 {
        selected == Err::<Option<&str>, SandboxModelError>(SandboxModelError::InvalidValue {
            field: "agent.operation.intent"
        })
    } else {
        selected == Ok::<Option<&str>, SandboxModelError>(original)
    };
    assert(exact); // checks refresh_origin_parse_input_rule with agent_operation_service_origin_client::check_refresh_origin_parse_input in agent_operation_service_origin::refresh_origin_requires_actual_parse_evidence
    let zero = refresh_origin_parse_input(0, Some("not a URL"));
    assert(zero is Err);
}

pub fn check_observed_service_origin(original: &str, parsed: Option<ServiceOriginParts<'_>>)
    requires parsed is Some ==> parsed->0.query is None
{
    let ghost observation = parsed;
    let actual = valid_observed_service_origin(Some(ObservedServiceOrigin { original, parts: parsed }));
    let missing = valid_observed_service_origin(None);
    let malformed = valid_observed_service_origin(Some(ObservedServiceOrigin {
        original: "not a URL", parts: None,
    }));
    let ghost expected = match observation {
        None => false,
        Some(parts) => {
            let text = original@;
            parts.scheme@ == "https"@ && parts.host is Some
                && parts.username@.len() == 0 && parts.password is None
                && parts.path@ == "/"@ && parts.query is None && parts.fragment is None
                && encode_utf8(text).len() <= 2048
                && (text.len() == 0 || (!text[0].is_whitespace() && !text.last().is_whitespace()))
        }
    };
    assert(missing && !malformed && actual == expected); // checks observed_service_origin_rule with agent_operation_service_origin_client::check_observed_service_origin in agent_operation_service_origin::refresh_origin_requires_actual_parse_evidence
}


}
