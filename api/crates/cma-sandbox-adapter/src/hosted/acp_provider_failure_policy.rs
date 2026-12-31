//! Select the fixed ACP provider diagnostic from the original credit and transport evidence.

use crate::acp_provider_status::provider_status;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_provider_failure_policy_spec.rs");

// RFC 9110 §§15.5.9, 15.6, and 15.6.5 define these HTTP statuses.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const REQUEST_TIMEOUT: u16 = 408;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const SERVER_ERROR_START: u16 = 500;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const SERVER_ERROR_END: u16 = 599;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const GATEWAY_TIMEOUT: u16 = 504;

// Cloudflare's 5xx error reference defines its connection and upstream timeouts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const CLOUDFLARE_CONNECTION_TIMEOUT: u16 = 522;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const CLOUDFLARE_UPSTREAM_TIMEOUT: u16 = 524;

// RFC 6585 §4 defines Too Many Requests.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const TOO_MANY_REQUESTS: u16 = 429;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderTransportClass {
    Timeout,
    Unavailable,
    RateLimited,
    Unclassified,
}

/// Specific timeout statuses take precedence over the general 5xx class.
#[cfg_attr(verus_keep_ghost, verus_spec(class =>
    ensures provider_transport_class_rule(status, class),
))]
pub fn provider_transport_class(status: Option<u16>) -> ProviderTransportClass {
    match status {
        Some(
            REQUEST_TIMEOUT
            | GATEWAY_TIMEOUT
            | CLOUDFLARE_CONNECTION_TIMEOUT
            | CLOUDFLARE_UPSTREAM_TIMEOUT,
        ) => ProviderTransportClass::Timeout,
        Some(SERVER_ERROR_START..=SERVER_ERROR_END) => ProviderTransportClass::Unavailable,
        Some(TOO_MANY_REQUESTS) => ProviderTransportClass::RateLimited,
        _ => ProviderTransportClass::Unclassified,
    }
}

/// A supplied explicit diagnostic needs original non-whitespace text.
#[cfg_attr(verus_keep_ghost, verus_spec(reported =>
    ensures provider_diagnostic_fallback_rule(diagnostic, reported),
))]
pub fn provider_diagnostic_fallback(diagnostic: Option<&str>) -> bool {
    match diagnostic {
        Some(text) => cma_runtime_wire::has_non_whitespace(text),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProviderFailurePlan<Credit> {
    Credit(Credit),
    Timeout,
    Unavailable,
    RateLimited,
    Diagnostic,
    Unknown,
}

/// A decoded credit refusal takes precedence over every transport or text heuristic.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures provider_failure_plan_rule(credit, message, explicit_error, plan),
))]
pub fn provider_failure_plan<Credit>(
    credit: Option<Credit>,
    message: &str,
    explicit_error: bool,
) -> ProviderFailurePlan<Credit> {
    if let Some(credit) = credit {
        return ProviderFailurePlan::Credit(credit);
    }
    let status = provider_status(message.as_bytes());
    let class = provider_transport_class(status);
    let plan = match class {
        ProviderTransportClass::Timeout => ProviderFailurePlan::Timeout,
        ProviderTransportClass::Unavailable => ProviderFailurePlan::Unavailable,
        ProviderTransportClass::RateLimited => ProviderFailurePlan::RateLimited,
        ProviderTransportClass::Unclassified => {
            let diagnostic = if explicit_error { Some(message) } else { None };
            if provider_diagnostic_fallback(diagnostic) {
                ProviderFailurePlan::Diagnostic
            } else {
                ProviderFailurePlan::Unknown
            }
        }
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(provider_failure_without_credit(message, explicit_error, plan, status, class));
    }
    plan
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderFailureText {
    pub capability: &'static str,
    pub summary: &'static str,
    pub append_continuation: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_failure_text_rule(plan, result)))]
pub fn provider_failure_text(
    plan: ProviderFailurePlan<(&'static str, &'static str)>,
) -> ProviderFailureText {
    let (capability, summary) = match plan {
        ProviderFailurePlan::Credit((capability, summary)) => {
            return ProviderFailureText {
                capability,
                summary,
                append_continuation: false,
            };
        }
        ProviderFailurePlan::Timeout => {
            ("upstream_timeout", "The upstream model service timed out.")
        }
        ProviderFailurePlan::Unavailable => (
            "upstream_unavailable",
            "The upstream model service is temporarily unavailable.",
        ),
        ProviderFailurePlan::RateLimited => (
            "upstream_rate_limited",
            "The upstream model service is limiting requests. Wait before sending another message.",
        ),
        ProviderFailurePlan::Diagnostic => (
            "provider_turn_failed",
            "The provider reported an error while processing this Turn. The underlying cause is unknown.",
        ),
        ProviderFailurePlan::Unknown => ("agent_turn_failed", "The Agent run failed."),
    };
    ProviderFailureText {
        capability,
        summary,
        append_continuation: true,
    }
}
