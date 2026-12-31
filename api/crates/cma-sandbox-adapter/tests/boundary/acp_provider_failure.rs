use cma_sandbox_adapter::acp_provider_failure_policy::{
    provider_diagnostic_fallback, provider_failure_plan, provider_transport_class,
    ProviderFailurePlan, ProviderTransportClass,
};
use cma_sandbox_adapter::{acp_credit_failure, acp_provider_failure};

#[test]
fn provider_status_separates_timeout_rate_limit_and_server_ranges() {
    use ProviderTransportClass::{RateLimited, Timeout, Unavailable, Unclassified};

    for status in [408, 504, 522, 524] {
        assert_eq!(provider_transport_class(Some(status)), Timeout);
    }
    assert_eq!(provider_transport_class(Some(429)), RateLimited);
    for status in [500, 503, 599] {
        assert_eq!(provider_transport_class(Some(status)), Unavailable);
    }
    for status in [None, Some(499), Some(600)] {
        assert_eq!(provider_transport_class(status), Unclassified);
    }
}

#[test]
fn provider_fallback_requires_nonempty_explicit_diagnostic() {
    assert!(provider_diagnostic_fallback(Some("failure")));
    assert!(provider_diagnostic_fallback(Some("\u{2003}failure")));
    assert!(!provider_diagnostic_fallback(Some("\t\n\u{2003}")));
    assert!(!provider_diagnostic_fallback(Some("")));
    assert!(!provider_diagnostic_fallback(None));
}

#[test]
fn provider_failure_plan_preserves_credit_precedence() {
    let message = "unexpected status 503: provider detail";
    assert_eq!(
        provider_failure_plan(Some("original credit outcome"), message, true),
        ProviderFailurePlan::Credit("original credit outcome")
    );
    assert_eq!(
        provider_failure_plan(None::<&str>, message, true),
        ProviderFailurePlan::Unavailable
    );
    assert_eq!(
        provider_failure_plan(None::<&str>, "\u{2003}provider detail", true),
        ProviderFailurePlan::Diagnostic
    );
    assert_eq!(
        provider_failure_plan(None::<&str>, "provider detail", false),
        ProviderFailurePlan::Unknown
    );
}

#[test]
fn original_credit_and_fixed_provider_diagnostics() {
    const CONTINUATION: &str = "The failed turn will not be replayed automatically. Earlier work may have completed; review the conversation before sending a new message to continue.";
    let credit = r#"unexpected status 402 Payment Required: {"error":"insufficient_credits","error_code":11300}"#;
    for bounded in [false, true] {
        assert_eq!(
            acp_provider_failure::normalize(credit, bounded, true),
            (
                "insufficient_credits".into(),
                acp_credit_failure::RECOVERY.into()
            )
        );
        for (message, explicit, capability, summary) in [
            ("unexpected status 524: private", false, "upstream_timeout", "The upstream model service timed out."),
            ("unexpected status 503: private", false, "upstream_unavailable", "The upstream model service is temporarily unavailable."),
            ("unexpected status 429: private", false, "upstream_rate_limited", "The upstream model service is limiting requests. Wait before sending another message."),
            ("private provider detail", true, "provider_turn_failed", "The provider reported an error while processing this Turn. The underlying cause is unknown."),
            ("private provider detail", false, "agent_turn_failed", "The Agent run failed."),
        ] {
            assert_eq!(
                acp_provider_failure::normalize(message, bounded, explicit),
                (capability.to_owned(), format!("{summary} {CONTINUATION}"))
            );
        }
    }
    assert_eq!(
        acp_provider_failure::unknown(),
        (
            "agent_turn_failed".into(),
            format!("The Agent run failed. {CONTINUATION}")
        )
    );
}
