//! The model records admitted from the provider catalogue.

use std::collections::BTreeSet;

use serde::Deserialize;

use crate::rules::{
    agent_model, catalogue_label, catalogue_size_allowed, catalogue_text_valid, CatalogueLabel,
};

pub use crate::rules::MAX_MODELS;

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
    if !catalogue_size_allowed(listing.data.len()) {
        return Err(InvalidCatalogue);
    }
    let mut ids = BTreeSet::new();
    let mut models = Vec::with_capacity(listing.data.len());
    for model in listing.data {
        if !catalogue_text_valid(&model.id) || !ids.insert(model.id.clone()) {
            return Err(InvalidCatalogue);
        }
        if !agent_model(&model.id) {
            continue;
        }
        let display_valid = model
            .display_name
            .as_deref()
            .is_some_and(catalogue_text_valid);
        let name_valid = model.name.as_deref().is_some_and(catalogue_text_valid);
        let label = match catalogue_label(display_valid, name_valid) {
            CatalogueLabel::DisplayName => {
                model.display_name.expect("chosen display name is present")
            }
            CatalogueLabel::ProviderName => model.name.expect("chosen provider name is present"),
            CatalogueLabel::Id => model.id.clone(),
        };
        models.push(CatalogueModel {
            id: model.id,
            label,
        });
    }
    models.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(models)
}
