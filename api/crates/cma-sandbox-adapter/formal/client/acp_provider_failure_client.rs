use cma_sandbox_adapter::acp_provider_failure_policy::{
    provider_diagnostic_fallback, provider_failure_plan, provider_failure_text, provider_failure_without_credit,
    provider_transport_class, ProviderFailurePlan, ProviderTransportClass,
};
use cma_sandbox_adapter::acp_provider_status::{status_at, status_scan_length};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_provider_transport_class(status: Option<u16>) {
    let classified = provider_transport_class(status);
    assert(status == Some(429u16) ==> classified is RateLimited); // checks provider_transport_class_rule with acp_provider_failure_client::check_provider_transport_class in acp_provider_failure::provider_status_separates_timeout_rate_limit_and_server_ranges
    let server = provider_transport_class(Some(599));
    let over = provider_transport_class(Some(600));
    let none = provider_transport_class(None);
    assert(server is Unavailable && over is Unclassified && none is Unclassified);
}

pub fn check_provider_diagnostic_fallback(diagnostic: Option<&str>) {
    let reported = provider_diagnostic_fallback(diagnostic);
    let ghost text = diagnostic->0@;
    let ghost has_text = diagnostic is Some && exists |i: int|
        0 <= i < text.len() && !(#[trigger] text[i]).is_whitespace();
    assert(reported ==> has_text); // checks provider_diagnostic_fallback_rule with acp_provider_failure_client::check_provider_diagnostic_fallback in acp_provider_failure::provider_fallback_requires_nonempty_explicit_diagnostic
    let literal = Some("x");
    let present = provider_diagnostic_fallback(literal);
    proof {
        reveal_strlit("x");
        let chars = literal->0@;
        assert(chars =~= seq!['x']);
        assert(exists |i: int| 0 <= i < chars.len() && !(#[trigger] chars[i]).is_whitespace()) by {
            assert(!chars[0].is_whitespace());
        }
    }
    assert(present);
    let absent = provider_diagnostic_fallback(None);
    assert(!absent);
}

pub fn check_provider_failure_precedence(credit: u64, message: &str, explicit_error: bool) {
    let chosen = provider_failure_plan(Some(credit), message, explicit_error);
    assert(chosen == ProviderFailurePlan::Credit(credit)); // checks provider_failure_plan_rule with acp_provider_failure_client::check_provider_failure_precedence in acp_provider_failure::provider_failure_plan_preserves_credit_precedence
    let recorded = provider_failure_plan(Some(7u64), "unexpected status 503: body", true);
    assert(recorded is Credit);
    let empty = "";
    let generic = provider_failure_plan(None::<u64>, empty, false);
    proof {
        reveal_strlit("");
        let bytes = empty.spec_bytes();
        assert(status_scan_length(bytes) == 0);
        assert forall |start: int| !#[trigger] status_at(bytes, start) by {
            assert(!status_at(bytes, start));
        };
        let (status, class) = choose |status: Option<u16>, class: ProviderTransportClass|
            provider_failure_without_credit(empty, false, generic, status, class);
        assert(status is None);
        assert(class is Unclassified);
    }
    assert(generic is Unknown);
}

pub fn check_provider_failure_text(capability: &'static str, summary: &'static str) {
    let unknown = provider_failure_text(ProviderFailurePlan::Unknown);
    assert(unknown.capability@ == "agent_turn_failed"@); // checks provider_failure_text_rule with acp_provider_failure_client::check_provider_failure_text in acp_provider_failure::original_credit_and_fixed_provider_diagnostics
    assert(unknown.summary@ == "The Agent run failed."@ && unknown.append_continuation);

    let credit = provider_failure_text(ProviderFailurePlan::Credit((capability, summary)));
    assert(credit.capability@ == capability@ && credit.summary@ == summary@);
    assert(!credit.append_continuation);

    let timeout = provider_failure_text(ProviderFailurePlan::Timeout);
    let unavailable = provider_failure_text(ProviderFailurePlan::Unavailable);
    let throttled = provider_failure_text(ProviderFailurePlan::RateLimited);
    let diagnostic = provider_failure_text(ProviderFailurePlan::Diagnostic);
    assert(timeout.capability@ == "upstream_timeout"@ && timeout.append_continuation);
    assert(unavailable.capability@ == "upstream_unavailable"@ && unavailable.append_continuation);
    assert(throttled.capability@ == "upstream_rate_limited"@ && throttled.append_continuation);
    assert(diagnostic.capability@ == "provider_turn_failed"@ && diagnostic.append_continuation);
}

}
