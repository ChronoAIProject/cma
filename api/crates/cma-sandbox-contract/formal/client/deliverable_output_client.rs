use cma_sandbox_contract::codex::deliverable_output::{
    deliverable_route, deliverable_disposition, deliverable_guidance, DeliverableDisposition,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_deliverable_route() {
    let selected = deliverable_route(true, Some("cma_access"), Some("describe_deliverable"));
    let other = deliverable_route(true, Some("cma_access"), Some("describe_deliverable_more"));
    let other_server = deliverable_route(true, Some("other"), Some("describe_deliverable"));
    let success = deliverable_route(false, Some("cma_access"), Some("describe_deliverable"));
    let absent = deliverable_route(true, None, Some("describe_deliverable"));
    assert(selected && !other && !other_server && !success && !absent); // checks deliverable_route_rule with deliverable_output_client::check_deliverable_route in deliverable_output::only_the_exact_failed_deliverable_route_is_selected
}

pub fn check_deliverable_disposition() {
    let server = Some("cma_access");
    let tool = Some("describe_deliverable");
    let transport = deliverable_disposition(true, server, tool, true, Some("runtime_busy"), Some(true));
    let unavailable = deliverable_disposition(true, server, tool, false, None, Some(true));
    let business = deliverable_disposition(true, server, tool, false, Some("runtime_busy"), Some(true));
    let unrelated = deliverable_disposition(true, server, Some("other"), true, Some("runtime_busy"), Some(true));
    let ghost local = business.is_some()
        && (business.unwrap() matches DeliverableDisposition::Business { code, retryable, guidance }
        && code@ == "runtime_busy"@ && retryable
        && guidance@ == "Wait before retrying the same resource with current authority."@);
    let ghost choices = transport.is_some() && transport.unwrap() is Transport
        && unavailable.is_some() && unavailable.unwrap() is Unavailable && unrelated.is_none();
    assert(choices && local); // checks deliverable_disposition_rule with deliverable_output_client::check_deliverable_disposition in deliverable_output::transport_refusal_hides_remote_text_even_with_recognized_business_guidance
}

pub fn check_deliverable_guidance() {
    let retry = deliverable_guidance("verification_unavailable", true);
    let stop = deliverable_guidance("verification_unavailable", false);
    let wrong = deliverable_guidance("runtime_busy", false);
    let unknown = deliverable_guidance("unrecognized remote text", true);
    let ghost retry_text = retry.is_some() && retry.unwrap()@ == "Wait before retrying the same resource with current authority."@;
    let ghost stop_text = stop.is_some() && stop.unwrap()@ == "Check service availability and configuration before trying again."@;
    assert(retry_text && stop_text && wrong.is_none() && unknown.is_none()); // checks deliverable_guidance_rule with deliverable_output_client::check_deliverable_guidance in deliverable_output::business_output_recognizes_both_allowed_retryability_values_but_hides_unknown_codes
}

}
