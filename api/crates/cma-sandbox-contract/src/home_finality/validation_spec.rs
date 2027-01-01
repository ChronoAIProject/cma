use vstd::string::StringSliceAdditionalSpecFns;
use cma_runtime_wire::provider_finality::{
    provider_finality_digest_rule, provider_finality_identifier_rule,
};

verus! {

pub open spec fn home_ack_fields_valid(operation: &str, version: &str, response: &str) -> bool {
    provider_finality_identifier_rule(operation@)
        && provider_finality_identifier_rule(version@)
        && provider_finality_digest_rule(response.spec_bytes())
}

pub open spec fn home_provision_fields_rule(
    recorded_scope: &str,
    attachment_scope: Option<&str>,
    operation: &str,
    version: &str,
    response: &str,
    result: Result<(), &'static str>,
) -> bool {
    if attachment_scope matches Some(scope) && scope@ != recorded_scope@ {
        result == Err("home creation receipt has another provider scope")
    } else if !home_ack_fields_valid(operation, version, response) {
        result == Err("original home creation acknowledgement is invalid")
    } else {
        result == Ok(())
    }
}

pub open spec fn home_delete_fields_rule(
    operation: &str,
    version: &str,
    response: &str,
    result: Result<(), &'static str>,
) -> bool {
    if home_ack_fields_valid(operation, version, response) {
        result == Ok(())
    } else {
        result == Err("home delete acknowledgement is invalid")
    }
}

pub open spec fn home_absence_fields_rule(
    recorded: &str,
    expected: &str,
    result: Result<(), &'static str>,
) -> bool {
    if recorded@ == expected@ {
        result == Ok(())
    } else {
        result == Err("home claim absence observation does not match its original acknowledgement")
    }
}

#[verifier::prophetic]
pub open spec fn home_original_match_rule<F: FnOnce() -> bool>(
    validated: bool,
    recorded_operation: &str,
    requested_operation: &str,
    native_authority: bool,
    requested_scope: Option<&str>,
    recorded_scope: &str,
    compare_request: F,
    result: bool,
) -> bool {
    if validated && recorded_operation@ == requested_operation@
        && !native_authority
        && (requested_scope matches Some(scope) && scope@ == recorded_scope@) {
        compare_request.ensures((), result)
    } else {
        !result
    }
}

#[verifier::prophetic]
pub open spec fn home_original_has_one_answer<F: FnOnce() -> bool>(
    validated: bool, recorded_operation: &str, requested_operation: &str, compare_request: F,
) -> bool {
    validated && recorded_operation@ == requested_operation@ ==>
        crate::home_routing::home_bool_has_one_answer(compare_request)
}

}
