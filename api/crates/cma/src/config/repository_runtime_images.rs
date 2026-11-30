//! Optional shared environment entry for the independent repository image lists.

use cma_effective_config::{BundleId, Origin};
use serde::Deserialize;

use super::bundle::select;

const BUNDLE: &str = "CHRONO_REPOSITORY_RUNTIME_IMAGES";
const PUBLIC: &str = "CHRONO_PUBLIC_REPOSITORY_VERIFIED_RUNTIME_IMAGES";
const MANAGED: &str = "CHRONO_GITHUB_REPOSITORY_RUNTIME_IMAGES";

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ImageLists {
    public: Option<String>,
    managed: Option<String>,
}

pub(super) fn with_observation(
    mut lookup: impl FnMut(&str) -> Result<Option<String>, String>,
    mut observe: impl FnMut(&str, Origin),
) -> Result<impl FnMut(&str) -> Result<Option<String>, String>, String> {
    let raw = lookup(BUNDLE)?;
    let lists: ImageLists = match raw.as_deref() {
        Some(raw) => {
            let invalid =
                || format!("{BUNDLE} must be a JSON object with public or managed string fields");
            // Serde also accepts positional arrays for structs. Require named policies.
            if !raw.trim_start().starts_with('{') {
                return Err(invalid());
            }
            serde_json::from_str(raw).map_err(|_| invalid())?
        }
        None => ImageLists::default(),
    };
    observe(BUNDLE, super::bundle::standalone_origin(raw.is_some()));
    // Use the existing validators and keep each standalone value authoritative.
    Ok(move |key: &str| {
        let standalone = lookup(key)?;
        let bundled = match key {
            PUBLIC => lists.public.as_ref(),
            MANAGED => lists.managed.as_ref(),
            _ => return Ok(standalone),
        };
        Ok(select(
            standalone,
            bundled,
            BundleId::RepositoryRuntimeImages,
            |origin| observe(key, origin),
        ))
    })
}
