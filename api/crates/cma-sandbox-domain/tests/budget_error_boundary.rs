#[test]
fn budget_errors_preserve_client_codes() {
    use cma_sandbox_domain::budget_error::BudgetError;

    for (error, code) in [
        (BudgetError::OwnerExhausted, "owner_budget_exhausted"),
        (BudgetError::TurnExhausted, "turn_budget_exhausted"),
        (BudgetError::Unavailable, "budget_unavailable"),
        (BudgetError::InvalidPolicy, "budget_unavailable"),
        (BudgetError::PlatformExhausted, "platform_budget_exhausted"),
    ] {
        assert_eq!(error.code(), code);
    }
}

#[test]
fn each_budget_refusal_keeps_its_texts() {
    use cma_sandbox_domain::budget_error::BudgetError;

    let ends = "Completed work is preserved; this turn will not replay automatically.";
    for (error, message, guidance) in [
        (
            BudgetError::OwnerExhausted,
            "owner budget is exhausted",
            format!("HTTP 402: The owner's model budget is exhausted. After the budget is restored or its daily window resets, send a new message to continue. {ends}"),
        ),
        (
            BudgetError::TurnExhausted,
            "turn budget is exhausted",
            format!("HTTP 402: This turn reached its model budget. Send a new message with a smaller scope after budget is available. {ends}"),
        ),
        (
            BudgetError::Unavailable,
            "budget usage is unavailable",
            format!("HTTP 402: Model budget accounting is unavailable. After accounting is restored, send a new message to continue. {ends}"),
        ),
        (
            BudgetError::InvalidPolicy,
            "budget policy is invalid",
            format!("HTTP 402: Model budget accounting is unavailable. After accounting is restored, send a new message to continue. {ends}"),
        ),
        (
            BudgetError::PlatformExhausted,
            "platform spend limit is reached",
            "The platform's spend limit for this period does not allow new work right now. Completed work is preserved. After the limit is raised, send a new message to continue; this turn will not replay automatically.".to_owned(),
        ),
    ] {
        assert_eq!(error.message(), message);
        assert_eq!(error.to_string(), message);
        assert_eq!(error.guidance(), guidance);
    }
}

/// The codec before its tags became rules.
mod derived {
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Serialize, Deserialize)]
    #[serde(rename = "BudgetError", rename_all = "snake_case")]
    pub enum BudgetErrorWire {
        OwnerExhausted,
        TurnExhausted,
        Unavailable,
        InvalidPolicy,
        PlatformExhausted,
    }
}

#[test]
fn stored_budget_errors_are_unchanged() {
    use cma_sandbox_domain::budget_error::{stored_budget_error, BudgetError};
    use derived::BudgetErrorWire;

    for (error, wire, tag) in [
        (
            BudgetError::OwnerExhausted,
            BudgetErrorWire::OwnerExhausted,
            "owner_exhausted",
        ),
        (
            BudgetError::TurnExhausted,
            BudgetErrorWire::TurnExhausted,
            "turn_exhausted",
        ),
        (
            BudgetError::Unavailable,
            BudgetErrorWire::Unavailable,
            "unavailable",
        ),
        (
            BudgetError::InvalidPolicy,
            BudgetErrorWire::InvalidPolicy,
            "invalid_policy",
        ),
        (
            BudgetError::PlatformExhausted,
            BudgetErrorWire::PlatformExhausted,
            "platform_exhausted",
        ),
    ] {
        let text = serde_json::to_string(&error).unwrap();
        assert_eq!(text, format!("\"{tag}\""));
        assert_eq!(text, serde_json::to_string(&wire).unwrap());
        assert_eq!(serde_json::from_str::<BudgetError>(&text).unwrap(), error);
        assert_eq!(stored_budget_error(wire as u32), Some(error));
    }
    assert_eq!(stored_budget_error(5), None);
    for text in [
        "\"owner_exhausted\"",
        "{\"unavailable\":null}",
        "{\"unavailable\":1}",
        "\"Unavailable\"",
        "\"other\"",
        "\"\"",
        "null",
        "0",
        "true",
        "[]",
        "[\"unavailable\"]",
        "{}",
        "{\"unavailable\":null,\"other\":null}",
        "",
        "\"unavailable",
    ] {
        let new = serde_json::from_str::<BudgetError>(text)
            .map(|error| format!("{error:?}"))
            .map_err(|e| e.to_string());
        let old = serde_json::from_str::<BudgetErrorWire>(text)
            .map(|error| format!("{error:?}"))
            .map_err(|e| e.to_string());
        assert_eq!(new, old, "{text}");
    }
}
