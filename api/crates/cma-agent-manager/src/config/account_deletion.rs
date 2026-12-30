//! Close deletion admission until the compatible access reader floor is deployed.

use crate::{erasure_config::parse_transaction_drain, feature_validation::strict_switch};

// formal: core — Read deletion admission and check configured text as a strict switch. | feature_validation::strict_switch
pub fn enabled(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<bool, String> {
    match lookup("CHRONO_ACCOUNT_DELETION_ENABLED")?.as_deref() {
        None => Ok(false),
        Some(value) => strict_switch(Some(value), false)
            .ok_or_else(|| "CHRONO_ACCOUNT_DELETION_ENABLED must be true or false".into()),
    }
}

// formal: core — Read consent retention and check configured text as a strict switch. | feature_validation::strict_switch
pub fn retain_legal_consents(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<bool, String> {
    const KEY: &str = "CHRONO_ERASURE_RETAIN_LEGAL_CONSENTS";
    match lookup(KEY)?.as_deref() {
        None => Ok(false),
        Some(value) => {
            strict_switch(Some(value), false).ok_or_else(|| format!("{KEY} must be true or false"))
        }
    }
}

// formal: core — Read sandbox claim admission and check configured text as a strict switch. | feature_validation::strict_switch
pub fn sandbox_claims(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<bool, String> {
    const KEY: &str = "CHRONO_ERASURE_SANDBOX_CLAIMS";
    match lookup(KEY)?.as_deref() {
        None => Ok(false),
        Some(value) => {
            strict_switch(Some(value), false).ok_or_else(|| format!("{KEY} must be true or false"))
        }
    }
}

// formal: core — Read the drain input and validate its configured decimal value. | erasure_config::parse_transaction_drain
pub fn transaction_drain(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<u64, String> {
    let invalid = || {
        "CHRONO_ACCOUNT_ERASURE_TRANSACTION_DRAIN_SECONDS must be an integer in 120..86400"
            .to_owned()
    };
    match lookup("CHRONO_ACCOUNT_ERASURE_TRANSACTION_DRAIN_SECONDS")? {
        None => Ok(120),
        Some(raw) => parse_transaction_drain(raw.as_bytes()).ok_or_else(invalid),
    }
}
