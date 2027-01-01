//! Explicit additive DDL. Startup only verifies; partial execution is restartable.
use futures_util::TryStreamExt;
use layer2_core::StoreError;
use mongodb::{
    bson::{doc, Document},
    options::IndexOptions,
    Database, IndexModel,
};

use super::COLLECTIONS;

mod controls;
mod index_contract;
mod recovery;
#[doc(hidden)]
pub mod rules;
mod validators;
use rules::{
    collection_plan, index_inventory_accepted, index_step, inventory_accepted, inventory_check,
    present_collections, schema_collection, schema_extras, CollectionPlan, IndexStep,
    InstalledCollection, InventoryCheck, InventoryObservation, SchemaCollection,
};
use validators::validator;

// The migration keeps a frozen copy of the original source inside its checksum.
pub const PUBLICATION_HEAD_INDEX: &str = "agent_log_publication_head";

// formal: no decision — Return the original refusal of an absent, partial or incompatible schema.
fn failed() -> StoreError {
    StoreError::Malformed("Agent log segment DDL is absent, partial or incompatible; run the reviewed additive migration".into())
}

// formal: no decision — Report a driver error as unavailable.
fn unavailable(error: mongodb::error::Error) -> StoreError {
    StoreError::Unavailable(format!("Agent log segment schema: {error}"))
}

// formal: core — Select the fixed index definitions of one collection. | MongoDB index models | Render the original names, keys and options of that collection. | agent_log_segments::schema::rules::schema_collection
fn indexes(name: &str) -> Vec<IndexModel> {
    let collection = schema_collection(name);
    let fields = match collection {
        SchemaCollection::Recovery => return recovery::indexes(),
        SchemaCollection::Segments => vec![
            (
                "agent_log_segment_ordinal",
                doc! {"agent_id":1,"incarnation":1,"ordinal":1},
            ),
            (
                "agent_log_segment_start",
                doc! {"agent_id":1,"incarnation":1,"start_seq":1},
            ),
        ],
        SchemaCollection::Publications => vec![
            (
                "agent_log_publication_key",
                doc! {"agent_id":1,"incarnation":1,"publication_key":1},
            ),
            (
                PUBLICATION_HEAD_INDEX,
                doc! {"agent_id":1,"incarnation":1,"head_revision":1},
            ),
        ],
        SchemaCollection::Evidence => vec![
            (
                "agent_log_evidence_generation",
                doc! {"agent_id":1,"incarnation":1,"evidence_generation":1,"_id":1},
            ),
            (
                "agent_log_evidence_key",
                doc! {"agent_id":1,"incarnation":1,"evidence_generation":1,"kind":1,"entity_key":1},
            ),
            (
                "agent_log_evidence_turn",
                doc! {"agent_id":1,"incarnation":1,"evidence_generation":1,"kind":1,"record.facts.turn_sequence":1,"entity_key":1},
            ),
            (
                "agent_log_evidence_approval",
                doc! {"agent_id":1,"incarnation":1,"evidence_generation":1,"kind":1,"record.epoch":1,"record.request_sequence":1,"entity_key":1},
            ),
        ],
        SchemaCollection::Audits => vec![
            ("agent_log_audit_key", doc! {"agent_id":1,"audit_id":1}),
            (
                "agent_log_audit_status",
                doc! {"agent_id":1,"incarnation":1,"status":1,"audit_id":1},
            ),
        ],
        SchemaCollection::Heads
        | SchemaCollection::Projections
        | SchemaCollection::Gates
        | SchemaCollection::Admissions
        | SchemaCollection::Unlisted => vec![],
    };
    let mut result: Vec<_> = fields
        .into_iter()
        .map(|(name, keys)| {
            IndexModel::builder()
                .keys(keys)
                .options(
                    IndexOptions::builder()
                        .name(name.to_string())
                        .unique(true)
                        .build(),
                )
                .build()
        })
        .collect();
    if schema_extras(collection).output_change {
        result.push(
            IndexModel::builder()
                .keys(doc! {"agent_id":1,"incarnation":1,"evidence_generation":1,
                "kind":1,"turn_sequence":1,"change_ordinal":1})
                .options(
                    IndexOptions::builder()
                        .name("agent_log_output_change_seek".to_owned())
                        .unique(true)
                        .partial_filter_expression(doc! {"kind":"output_change"})
                        .build(),
                )
                .build(),
        );
    }
    if schema_extras(collection).admission_key {
        result.push(
            IndexModel::builder()
                .keys(doc! {"agent_id":1,"incarnation":1,"publication_key":1})
                .options(
                    IndexOptions::builder()
                        .name("agent_log_admission_key".to_owned())
                        .unique(true)
                        .build(),
                )
                .build(),
        );
    }
    result
}

/// Startup verifies only. An entirely absent inventory is supported before
/// activation; partial inventory never authorizes fallback or startup DDL.
// formal: core — Accept a complete inventory, or none while no Agent uses segments. | MongoDB driver | Count the listed collections, then ask only for the fact that this count needs. | agent_log_segments::schema::rules::inventory_accepted
pub async fn verify(database: &Database) -> Result<(), StoreError> {
    let names = database
        .list_collection_names()
        .await
        .map_err(unavailable)?;
    let present = present_collections(&names, COLLECTIONS);
    let observed = match inventory_check(present, COLLECTIONS.len()) {
        InventoryCheck::Agents => InventoryObservation::Agents {
            segmented: database
                .collection::<Document>("agents")
                .find_one(doc! {"document_schema_version":2_i64})
                .projection(doc! {"_id":1})
                .await
                .map_err(unavailable)?
                .is_some(),
        },
        InventoryCheck::Steps => InventoryObservation::Steps {
            pending: pending(database).await?.len(),
        },
        InventoryCheck::Partial => InventoryObservation::Partial,
    };
    if inventory_accepted(observed) {
        Ok(())
    } else {
        Err(failed())
    }
}

enum Step {
    Collection(&'static str),
    Index(&'static str, Box<IndexModel>),
}

/// Inspect the existing contract before any additive operation. Partial
/// progress must not conceal incompatible earlier DDL.
// formal: core — Compare every existing collection and index with its definition before any change. | MongoDB driver and BSON equality | Observe the installed options, then list what is missing in the fixed order. | agent_log_segments::schema::rules::index_step
async fn pending(database: &Database) -> Result<Vec<Step>, StoreError> {
    let mut cursor = database.list_collections().await.map_err(unavailable)?;
    let mut actual = std::collections::HashMap::new();
    while let Some(spec) = cursor.try_next().await.map_err(unavailable)? {
        if COLLECTIONS.contains(&spec.name.as_str()) {
            actual.insert(spec.name.clone(), spec);
        }
    }
    let mut pending = Vec::new();
    for name in COLLECTIONS {
        let installed = actual.get(*name).map(|spec| InstalledCollection {
            same_validator: spec.options.validator == Some(validator(name)),
            strict: spec.options.validation_level
                == Some(mongodb::options::ValidationLevel::Strict),
            refuses_writes: spec.options.validation_action
                == Some(mongodb::options::ValidationAction::Error),
            collated: spec.options.collation.is_some(),
            capped: spec.options.capped,
        });
        match collection_plan(installed) {
            CollectionPlan::Create => {
                pending.push(Step::Collection(name));
                pending.extend(
                    indexes(name)
                        .into_iter()
                        .map(|index| Step::Index(name, Box::new(index))),
                );
                continue;
            }
            CollectionPlan::Refuse => return Err(failed()),
            CollectionPlan::CompareIndexes => {}
        }
        let actual: Vec<_> = database
            .collection::<Document>(name)
            .list_indexes()
            .await
            .map_err(unavailable)?
            .try_collect()
            .await
            .map_err(unavailable)?;
        let expected = indexes(name);
        // A complete inventory is part of the contract: an unrelated index can
        // reject otherwise valid writes or change a consumer's query plan.
        let defined = |index: &IndexModel| {
            expected
                .iter()
                .any(|expected| index_contract::matches(index, expected))
        };
        if !index_inventory_accepted(&actual, index_contract::primary_matches, defined) {
            return Err(failed());
        }
        for expected in expected {
            let expected_name = expected.options.as_ref().and_then(|o| o.name.as_ref());
            let step = index_step(
                &actual,
                |index: &IndexModel| {
                    (
                        index.keys.iter().eq(expected.keys.iter()),
                        index.options.as_ref().and_then(|o| o.name.as_ref()) == expected_name,
                    )
                },
                |index: &IndexModel| index_contract::matches(index, &expected),
            );
            match step {
                IndexStep::Create => pending.push(Step::Index(name, Box::new(expected))),
                IndexStep::Installed => {}
                IndexStep::Refuse => return Err(failed()),
            }
        }
    }
    Ok(pending)
}

// formal: core — Count the missing collections and indexes. | agent_log_segments::schema::rules::index_step
pub async fn pending_count(database: &Database) -> Result<usize, StoreError> {
    Ok(pending(database).await?.len())
}

/// One majority-acknowledged unit. The shared runner owns authority, source
/// identity, checksum, lease renewal and the durable completion receipt.
// formal: core — Add the first missing part and compare the whole inventory again. | MongoDB driver | Create it with the fixed definition under a majority write; nothing missing changes nothing. | agent_log_segments::schema::rules::index_step
pub async fn apply_next(database: &Database) -> Result<bool, StoreError> {
    let Some(step) = pending(database).await?.into_iter().next() else {
        return Ok(false);
    };
    match step {
        Step::Collection(name) => {
            database
                .create_collection(name)
                .validator(validator(name))
                .validation_level(mongodb::options::ValidationLevel::Strict)
                .validation_action(mongodb::options::ValidationAction::Error)
                .write_concern(mongodb::options::WriteConcern::majority())
                .await
                .map_err(unavailable)?;
        }
        Step::Index(name, index) => {
            database
                .collection::<Document>(name)
                .create_index(*index)
                .write_concern(mongodb::options::WriteConcern::majority())
                .await
                .map_err(unavailable)?;
        }
    }
    pending(database).await?;
    Ok(true)
}

#[cfg(test)]
mod recorded_contract {
    use sha2::{Digest, Sha256};

    /// Digests of the validators and indexes before this module was shared.
    const RECORDED: [(&str, usize, &str, &str); 9] = [
        (
            "agent_log_heads",
            0,
            "b04ced937a3026c660adc672ef435ea48e757c26f42dab2c9c1878b72c9e2593",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
        (
            "agent_log_segments",
            2,
            "046e0cb321b996f7787f22151c0befcee049c8320a2b20335b0cd08dee6ba873",
            "67a07a1f7a289aa7f3f8fe17bcf4253288860cd6552ee94c814889dba2557efa",
        ),
        (
            "agent_log_publications",
            2,
            "fcbb8e8c58223b843f79b5bddf64a706c837d13ad11578e0403d3ea1f559571a",
            "940bdc02ba57d98298ae9f6ef0b11d97fb18162f36e785893283593ea3e65a56",
        ),
        (
            "agent_log_projections",
            0,
            "617b5e944045586e0a4af5dc95e2a145d9b377aa21a5f1b9d923341464ad2ca9",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
        (
            "agent_log_evidence",
            5,
            "8c70e570b1ddd26042c93c4ff83f954a4f7942fb3fbacd4ac43b3a4b19706e38",
            "2eddd35f0a9cb67eabf98e11c199ae373b04bd518863018cf2ebfc871f14c47f",
        ),
        (
            "agent_log_audits",
            2,
            "b1ac976e8e51472931e606bd0c44e40beba2c19af533cbd3194c0185480f4147",
            "c0430917d84e8d09c639d31fa70d2cea66fc6fad83b225bb204224212ecf9435",
        ),
        (
            "agent_log_gates",
            0,
            "683dc37efd9a62165a1b5ae70448b874a04a82527bb816101135903f002e2390",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
        (
            "agent_log_admissions",
            1,
            "32d9103bdb445f908b5ac2364f536751e35b8b915a221eced199347a2a2bc065",
            "e1cfa616b6ba81814d3005e38e984d83a600e402255871ed105339a07d56ee76",
        ),
        (
            "agent_capacity_recovery_work",
            3,
            "0e071fcc47d886eb71577af2fe428ab118a015e225fb9f1876fddd50d024eddf",
            "c252b8ab8e8c8c267f98c52ac97a9dbc053a85c72ae5914d40f9ceeebaf039c3",
        ),
    ];

    #[test]
    fn every_validator_and_index_keeps_its_recorded_bytes() {
        let digest = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
        assert_eq!(super::COLLECTIONS, RECORDED.map(|recorded| recorded.0));
        for (name, count, validator, indexes) in RECORDED {
            let stored = super::validator(name).to_vec().unwrap();
            assert_eq!(digest(&stored), validator, "{name}");
            let installed = super::indexes(name);
            assert_eq!(installed.len(), count, "{name}");
            let stored: Vec<_> = installed
                .iter()
                .flat_map(|index| mongodb::bson::serialize_to_vec(index).unwrap())
                .collect();
            assert_eq!(digest(&stored), indexes, "{name}");
        }
    }
}
