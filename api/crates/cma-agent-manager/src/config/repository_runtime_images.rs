//! Optional shared environment entry for the independent repository image lists.

use crate::access_config_decision::has_byte_prefix;
use crate::config_list_decision::config_nonblank;
use crate::startup_gate_decision::bundle_value;
use std::borrow::Cow;

use serde::Deserialize;

const BUNDLE: &str = "CHRONO_REPOSITORY_RUNTIME_IMAGES";

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ImageLists {
    public: Option<String>,
    managed: Option<String>,
}

// formal: core — Require a JSON object and apply the proved per-key fallback only after the standalone lookup. | access_config_decision::has_byte_prefix
pub fn with_bundle(
    mut lookup: impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<impl FnMut(&str) -> Result<Option<String>, String>, String> {
    let lists: ImageLists = match lookup(BUNDLE)? {
        Some(raw) => {
            let invalid =
                || format!("{BUNDLE} must be a JSON object with public or managed string fields");
            // Serde also accepts positional arrays for structs. Require named policies.
            let trimmed = config_nonblank(&raw);
            if !has_byte_prefix(trimmed.as_deref().unwrap_or_default().as_bytes(), b"{") {
                return Err(invalid());
            }
            serde_json::from_str(&raw).map_err(|_| invalid())?
        }
        None => ImageLists::default(),
    };
    // Use the existing validators and keep each standalone value authoritative.
    Ok(move |key: &str| {
        let standalone = lookup(key)?.map(Cow::Owned);
        let fallback = crate::process_config_decision::repository_image_value(
            key,
            lists.public.as_deref(),
            lists.managed.as_deref(),
        )
        .map(Cow::Borrowed);
        Ok(bundle_value(standalone, fallback).map(Cow::into_owned))
    })
}
