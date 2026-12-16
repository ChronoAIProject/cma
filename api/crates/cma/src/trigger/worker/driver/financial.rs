use layer2_core::sandbox::financial_admission::{FinancialAdmissionError, RestrictionReason};

use super::LaunchResourceError;

pub(super) fn classify(error: FinancialAdmissionError) -> LaunchResourceError {
    let code = error.code();
    match error {
        FinancialAdmissionError::Unavailable => {
            LaunchResourceError::retryable(code, "Sandbox funding is temporarily unavailable")
        }
        FinancialAdmissionError::Restricted { reason, .. } => {
            let detail = match reason {
                RestrictionReason::BufferExceeded => "The Sandbox funding buffer is exhausted",
                RestrictionReason::ServiceLimit => {
                    "The Sandbox service limit restricts this launch"
                }
                RestrictionReason::AccountSuspended => "The funding account is suspended",
            };
            LaunchResourceError::terminal(code, detail)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_funding_restriction_is_terminal_but_an_outage_is_retryable() {
        let restricted = classify(FinancialAdmissionError::Restricted {
            reason: RestrictionReason::AccountSuspended,
            account_ref: "fixture-account".into(),
            standing_revision: 42,
            top_up_url: reqwest::Url::parse("https://identity.example/billing")
                .map(Box::new)
                .unwrap(),
        });
        assert_eq!(restricted.code, "sandbox_funding_restricted");
        assert_eq!(restricted.safe_detail, "The funding account is suspended");
        assert!(!restricted.retryable);

        let outage = classify(FinancialAdmissionError::Unavailable);
        assert_eq!(outage.code, "sandbox_funding_unavailable");
        assert!(outage.retryable);
    }
}
