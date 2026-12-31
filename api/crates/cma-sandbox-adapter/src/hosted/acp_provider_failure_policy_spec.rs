use vstd::string::StringSliceAdditionalSpecFns;

verus! {

use crate::acp_provider_status::provider_status_rule;

pub open spec fn provider_transport_class_rule(status: Option<u16>, result: ProviderTransportClass) -> bool {
    let timeout = status == Some(408u16) || status == Some(504u16)
        || status == Some(522u16) || status == Some(524u16);
    let server = status is Some && 500 <= status->0 <= 599;
    let throttled = status == Some(429u16);
    &&& (result is Timeout <==> timeout)
    &&& (result is Unavailable <==> server && !timeout)
    &&& (result is RateLimited <==> throttled)
    &&& (result is Unclassified <==> !timeout && !server && !throttled)
}

pub open spec fn provider_diagnostic_fallback_rule(diagnostic: Option<&str>, reported: bool) -> bool {
    match diagnostic {
        None => !reported,
        Some(text) => reported <==> (exists |i: int|
            0 <= i < text@.len() && !(#[trigger] text@[i]).is_whitespace()),
    }
}

pub open spec fn provider_failure_plan_rule<Credit>(
    credit: Option<Credit>, message: &str, explicit_error: bool, plan: ProviderFailurePlan<Credit>,
) -> bool {
    match credit {
        Some(original) => plan == ProviderFailurePlan::Credit(original),
        None => exists |status: Option<u16>, class: ProviderTransportClass|
            #[trigger] provider_failure_without_credit(message, explicit_error, plan, status, class),
    }
}

pub open spec fn provider_failure_without_credit<Credit>(
    message: &str, explicit_error: bool, plan: ProviderFailurePlan<Credit>,
    status: Option<u16>, class: ProviderTransportClass,
) -> bool {
    &&& provider_status_rule(message.spec_bytes(), status)
    &&& provider_transport_class_rule(status, class)
    &&& match class {
        ProviderTransportClass::Timeout => plan is Timeout,
        ProviderTransportClass::Unavailable => plan is Unavailable,
        ProviderTransportClass::RateLimited => plan is RateLimited,
        ProviderTransportClass::Unclassified => {
            let diagnostic = if explicit_error { Some(message) } else { None };
            (plan is Diagnostic && provider_diagnostic_fallback_rule(diagnostic, true))
                || (plan is Unknown && provider_diagnostic_fallback_rule(diagnostic, false))
        },
    }
}

pub open spec fn provider_failure_text_rule(
    plan: ProviderFailurePlan<(&'static str, &'static str)>, text: ProviderFailureText,
) -> bool {
    &&& text.append_continuation == !(plan is Credit)
    &&& match plan {
        ProviderFailurePlan::Credit((capability, summary)) => {
            text.capability@ == capability@ && text.summary@ == summary@
        },
        ProviderFailurePlan::Timeout => text.capability@ == "upstream_timeout"@
            && text.summary@ == "The upstream model service timed out."@,
        ProviderFailurePlan::Unavailable => text.capability@ == "upstream_unavailable"@
            && text.summary@ == "The upstream model service is temporarily unavailable."@,
        ProviderFailurePlan::RateLimited => text.capability@ == "upstream_rate_limited"@
            && text.summary@ == "The upstream model service is limiting requests. Wait before sending another message."@,
        ProviderFailurePlan::Diagnostic => text.capability@ == "provider_turn_failed"@
            && text.summary@ == "The provider reported an error while processing this Turn. The underlying cause is unknown."@,
        ProviderFailurePlan::Unknown => text.capability@ == "agent_turn_failed"@
            && text.summary@ == "The Agent run failed."@,
    }
}

}
