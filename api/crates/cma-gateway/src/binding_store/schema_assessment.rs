//! Inspect the binding-specific index manifest without modifying the database.
use super::BindingSafety;
use crate::rules::binding_schema::{
    binding_index_action, legacy_binding_index, BindingIndexAction, BindingIndexObservation,
};
use mongodb::{bson::Document, Database};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum BindingSchemaFinding<InspectionError> {
    MissingCollection,
    MissingQueryIndex,
    MissingUniqueIndex,
    LegacyBindingIndex,
    DefinitionMismatch,
    Inspection(InspectionError),
}

pub struct BindingSchemaAssessment<InspectionError> {
    pub capability: BindingSafety,
    pub findings: BTreeSet<BindingSchemaFinding<InspectionError>>,
}

// formal: core — Visit the versioned manifest in order. Apply the checked legacy-index and observation rules to the BSON metadata before recording capability. | rules::binding_schema::binding_index_action
pub async fn inspect_binding_schema<InspectionError: Ord>(
    database: &Database,
    collections: &[&str],
    legacy_agent_index: &str,
    inspect_collection: impl AsyncFn(&Database, &str) -> Result<Option<Vec<Document>>, InspectionError>,
    indexes: impl Fn(&str) -> Vec<Document>,
    missing: impl Fn(&[Document], &Document) -> Result<Vec<Document>, &'static str>,
) -> BindingSchemaAssessment<InspectionError> {
    use BindingSchemaFinding as Finding;

    let mut assessment = BindingSchemaAssessment {
        capability: BindingSafety::default(),
        findings: BTreeSet::new(),
    };
    for &collection in collections {
        let existing = match inspect_collection(database, collection).await {
            Ok(Some(existing)) => existing,
            Ok(None) => {
                assessment.findings.insert(Finding::MissingCollection);
                continue;
            }
            Err(finding) => {
                assessment.findings.insert(Finding::Inspection(finding));
                continue;
            }
        };
        if existing.iter().any(|index| {
            let previous_key = index.get_document("key").ok().and_then(|key| {
                key.get_i32("record.agent_id")
                    .ok()
                    .map(|order| (key.len(), order))
            });
            legacy_binding_index(
                collection,
                index.get_str("name").ok(),
                legacy_agent_index,
                previous_key,
            )
        }) {
            assessment.findings.insert(Finding::LegacyBindingIndex);
        }
        for desired in indexes(collection) {
            let unique = desired.get_bool("unique").unwrap_or(false);
            let observed = match missing(&existing, &desired) {
                Ok(pending) if pending.is_empty() => BindingIndexObservation::Present,
                Ok(_) => BindingIndexObservation::Missing,
                Err(_) => BindingIndexObservation::Drift,
            };
            match binding_index_action(observed, unique, desired.get_str("name").ok()) {
                BindingIndexAction::Observe(name) => assessment.capability.observe(name),
                BindingIndexAction::MissingUnique => {
                    assessment.findings.insert(Finding::MissingUniqueIndex);
                }
                BindingIndexAction::MissingQuery => {
                    assessment.findings.insert(Finding::MissingQueryIndex);
                }
                BindingIndexAction::Mismatch => {
                    assessment.findings.insert(Finding::DefinitionMismatch);
                }
            }
        }
    }
    assessment
}
