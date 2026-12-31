//! One majority-durable colour palette per owner, beside the Sandbox records.
//!
//! The palette is its own collection because the Sandbox record is read with
//! unknown fields denied: a colour stored inside it would make a rolled-back
//! reader refuse every coloured Sandbox, while this collection is simply
//! ignored by a reader that predates it.

use std::collections::BTreeMap;

use async_trait::async_trait;
use layer2_core::sandbox::colors::{OwnerSandboxColors, SandboxColor, SandboxColorStore};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::{SandboxId, SubjectId};
use mongodb::bson::doc;
use serde::{Deserialize, Serialize};

use crate::CoreStore;
use cma_kit_mongo::transactions::is_duplicate_key;

pub mod rules;

use rules::{
    fresh_palette_assignment, palette_store_write, palette_update_confirmed,
    validate_palette_header, PaletteHeaderError, PaletteStoreWrite,
};

pub const COLLECTION: &str = "sandbox_colors";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Assignment {
    sandbox_id: String,
    color: SandboxColor,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Palette {
    /// The owner's subject: one palette per owner makes every assignment a
    /// single-document compare-and-set.
    #[serde(rename = "_id")]
    owner: String,
    document_schema_version: i64,
    revision: i64,
    colors: Vec<Assignment>,
}

impl CoreStore {
    // formal: core — Read the owner row and forward every stored row through palette validation. | MongoDB driver | Map a missing row to the existing empty palette. | sandbox_colors::rules::validate_palette_header
    async fn read_palette(
        &self,
        owner: &SubjectId,
    ) -> Result<OwnerSandboxColors, SandboxStoreError> {
        let Some(palette) = self
            .sandbox_color_rows()
            .find_one(doc! {"_id": owner.as_str()})
            .await
            .map_err(unavailable)?
        else {
            return Ok(OwnerSandboxColors::default());
        };
        read(owner, palette)
    }

    // formal: core — Create the first revision or append to the exact observed revision without overwriting a colour. | MongoDB driver and BSON serialization | The same input assignments supply both the exclusion and the append. | sandbox_colors::rules::palette_store_write
    async fn write_palette(
        &self,
        owner: &SubjectId,
        expected_revision: u64,
        assignments: &[(SandboxId, SandboxColor)],
    ) -> Result<(), SandboxStoreError> {
        let rows: Vec<Assignment> = assignments
            .iter()
            .map(|(sandbox, color)| Assignment {
                sandbox_id: sandbox.to_string(),
                color: *color,
            })
            .collect();
        let plan = match palette_store_write(owner.as_str(), expected_revision) {
            PaletteStoreWrite::Create {
                owner,
                schema,
                revision,
            } => {
                let palette = Palette {
                    owner: owner.to_owned(),
                    document_schema_version: schema,
                    revision,
                    colors: rows,
                };
                return match self.sandbox_color_rows().insert_one(&palette).await {
                    Ok(_) => Ok(()),
                    // Another reader created this owner's palette first.
                    Err(error) if is_duplicate_key(&error) => Err(SandboxStoreError::Conflict),
                    Err(error) => Err(unavailable(error)),
                };
            }
            PaletteStoreWrite::Advance(plan) => plan,
            PaletteStoreWrite::InvalidRevision => return Err(corrupt("revision")),
        };
        let ids: Vec<&str> = rows.iter().map(|row| row.sandbox_id.as_str()).collect();
        let rows = mongodb::bson::serialize_to_bson(&rows).map_err(|_| corrupt("assignment"))?;
        let (owner_field, owner) = plan.owner;
        let (current, expected) = plan.previous;
        let (sandbox_field, excludes) = plan.exclude;
        let (set, revision_field, next) = plan.set;
        let (push, assignments_field, each) = plan.append;
        let result = self
            .sandbox_color_rows()
            .update_one(
                doc! {
                    owner_field: owner,
                    current: expected,
                    sandbox_field: {excludes: ids},
                },
                doc! {set: {revision_field: next}, push: {assignments_field: {each: rows}}},
            )
            .await
            .map_err(unavailable)?;
        if !palette_update_confirmed(result.matched_count) {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }
}

#[async_trait]
impl SandboxColorStore for CoreStore {
    // formal: blocked — Forward the owner to the palette read. | async trait | No choice here. Decided by sandbox_colors::rules::validate_palette_header. | sandbox_colors::the_store_port_reads_and_writes_one_owner_palette
    async fn owner_colors(
        &self,
        owner: &SubjectId,
    ) -> Result<OwnerSandboxColors, SandboxStoreError> {
        self.read_palette(owner).await
    }

    // formal: blocked — Forward the owner, observed revision and assignments to the palette write. | async trait | No choice here. Decided by sandbox_colors::rules::palette_store_write. | sandbox_colors::the_store_port_reads_and_writes_one_owner_palette
    async fn record(
        &self,
        owner: &SubjectId,
        expected_revision: u64,
        assignments: &[(SandboxId, SandboxColor)],
    ) -> Result<(), SandboxStoreError> {
        self.write_palette(owner, expected_revision, assignments)
            .await
    }
}

// formal: core — Check the stored schema, positive revision, owner and distinct Sandbox IDs in order. | BTreeMap and BSON record | Keep the exact refusal field for an invalid palette. | sandbox_colors::rules::validate_palette_header
fn read(owner: &SubjectId, palette: Palette) -> Result<OwnerSandboxColors, SandboxStoreError> {
    let revision = validate_palette_header(
        palette.document_schema_version,
        palette.revision,
        &palette.owner,
        owner.as_str(),
    )
    .map_err(|error| match error {
        PaletteHeaderError::Schema => corrupt("schema version"),
        PaletteHeaderError::Revision => corrupt("revision"),
        PaletteHeaderError::Owner => corrupt("owner"),
    })?;
    let mut colors = BTreeMap::new();
    for row in palette.colors {
        let previous = colors.insert(SandboxId(row.sandbox_id), row.color);
        if !fresh_palette_assignment(previous.as_ref()) {
            return Err(corrupt("duplicate sandbox"));
        }
    }
    Ok(OwnerSandboxColors { revision, colors })
}

// formal: no decision — Convert every driver failure to the existing public storage error.
fn unavailable(_: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable("sandbox colour storage unavailable".into())
}

// formal: no decision — Format the existing corrupt-field error.
fn corrupt(field: &str) -> SandboxStoreError {
    SandboxStoreError::Corrupt(format!("sandbox colour palette has an invalid {field}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DOCUMENT_SCHEMA_VERSION;

    fn palette(owner: &str, revision: i64, colors: &[(&str, &str)]) -> Palette {
        Palette {
            owner: owner.into(),
            document_schema_version: DOCUMENT_SCHEMA_VERSION,
            revision,
            colors: colors
                .iter()
                .map(|(sandbox, color)| Assignment {
                    sandbox_id: (*sandbox).into(),
                    color: SandboxColor::parse(color).unwrap(),
                })
                .collect(),
        }
    }

    #[test]
    fn stored_palettes_are_checked_before_use() {
        let owner = SubjectId::new("owner");
        let read_back = read(&owner, palette("owner", 2, &[("sbx_a", "#2f96fa")])).unwrap();
        assert_eq!(read_back.revision, 2);
        assert_eq!(
            read_back.colors.get(&SandboxId("sbx_a".into())),
            Some(&SandboxColor::parse("#2f96fa").unwrap())
        );
        for invalid in [
            palette("other", 1, &[]),
            palette("owner", 0, &[]),
            palette("owner", 1, &[("sbx_a", "#2f96fa"), ("sbx_a", "#62d079")]),
            Palette {
                document_schema_version: DOCUMENT_SCHEMA_VERSION + 1,
                ..palette("owner", 1, &[])
            },
        ] {
            assert!(matches!(
                read(&owner, invalid),
                Err(SandboxStoreError::Corrupt(_))
            ));
        }
    }

    #[test]
    fn stored_colours_keep_their_single_spelling() {
        let stored =
            mongodb::bson::serialize_to_document(&palette("owner", 1, &[("sbx_a", "#2f96fa")]))
                .unwrap();
        let colors = stored.get_array("colors").unwrap();
        let first = colors[0].as_document().unwrap();
        assert_eq!(first.get_str("color").unwrap(), "#2f96fa");
        let mut tampered = first.clone();
        tampered.insert("color", "#2F96FA");
        assert!(mongodb::bson::deserialize_from_document::<Assignment>(tampered).is_err());
    }
}
