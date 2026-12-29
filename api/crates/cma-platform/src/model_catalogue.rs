//! The model records admitted from the provider catalogue.

use std::collections::BTreeSet;

use serde::Deserialize;

pub const MAX_MODELS: usize = 1000;

#[derive(Debug, PartialEq, Eq)]
pub struct CatalogueModel {
    pub id: String,
    pub label: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct InvalidCatalogue;

#[derive(Deserialize)]
struct Listing {
    data: Vec<Model>,
}
#[derive(Deserialize)]
struct Model {
    id: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

pub fn parse(body: &[u8]) -> Result<Vec<CatalogueModel>, InvalidCatalogue> {
    let listing: Listing = serde_json::from_slice(body).map_err(|_| InvalidCatalogue)?;
    if listing.data.len() > MAX_MODELS {
        return Err(InvalidCatalogue);
    }
    let mut ids = BTreeSet::new();
    let mut models = Vec::with_capacity(listing.data.len());
    for model in listing.data {
        if !valid_text(&model.id) || !ids.insert(model.id.clone()) {
            return Err(InvalidCatalogue);
        }
        if !agent_model(&model.id) {
            continue;
        }
        let label = model
            .display_name
            .filter(|name| valid_text(name))
            .or_else(|| model.name.filter(|name| valid_text(name)))
            .unwrap_or_else(|| model.id.clone());
        models.push(CatalogueModel {
            id: model.id,
            label,
        });
    }
    models.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(models)
}

/// Chrono's catalogue mixes text and image models without capability metadata.
/// Keep this admitted ID contract aligned with the managed ACP catalogue:
/// ^gpt-[0-9][A-Za-z0-9._-]*$ or codex-auto-review. Entries are still discovered
/// from the exact Sandbox service; this predicate never adds catalogue rows.
fn agent_model(id: &str) -> bool {
    id == "codex-auto-review"
        || id.strip_prefix("gpt-").is_some_and(|suffix| {
            suffix.as_bytes().first().is_some_and(u8::is_ascii_digit)
                && suffix
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        })
}
fn valid_text(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value.trim() == value
        && !value.chars().any(char::is_control)
}
