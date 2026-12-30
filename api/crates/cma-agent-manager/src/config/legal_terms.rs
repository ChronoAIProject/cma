//! Operator-published terms and privacy notice that owners must accept.
//!
//! One setting carries the version and both document URLs, separated by
//! single spaces, so publishing terms costs one deployment environment entry.
//! Leaving it unset publishes no documents and records no consent.

use layer2_core::legal_consent::LegalTerms;

use crate::domain_config_decision::legal_terms_separators;

const KEY: &str = "CHRONO_LEGAL_TERMS";

// formal: blocked — Read the optional setting and ask the lower LegalTerms type to validate the three fields. | domain_config_boundary::legal_terms_keep_field_order_and_error_precedence
pub fn from_lookup(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<Option<LegalTerms>, String> {
    let Some(value) = lookup(KEY)?.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let Some((first, second)) = legal_terms_separators(value.as_bytes()) else {
        return Err(format!(
            "{KEY} must be \"<version> <terms URL> <privacy URL>\" separated by single spaces"
        ));
    };
    // The two indices point to ASCII spaces, so both sides are UTF-8 boundaries.
    LegalTerms::new(
        &value[..first],
        &value[first + 1..second],
        &value[second + 1..],
    )
    .map(Some)
    .map_err(|error| format!("{KEY}: {error}"))
}
