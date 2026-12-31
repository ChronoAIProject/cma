//! Shared schema operations. Inspection follows the same definitions as execution.
use super::*;
use crate::schema_rules::{
    can_report_absent_namespace, check_marker_history, exact_index_action, index_options_match,
    migration_update, namespace_missing, needs_schema_name, same_index_name, schema_absence_failed,
    schema_inspection_missing, schema_mode, text_index_key, text_language_matches,
    version_marker_plan, ExactIndexAction, IndexFields, SchemaMode, UpdatePlan,
};
use futures_util::TryStreamExt;
use mongodb::{options::IndexOptions, IndexModel};
use std::cell::{Cell, RefCell};

#[path = "schema_collections.rs"]
mod collections;
pub use collections::{
    collection, collection_with_guarded_replacement, collection_with_predecessors,
};

tokio::task_local! { static INSPECTION: Cell<bool>; }
tokio::task_local! { static DEFINITION: RefCell<Sha256>; }

/// Discover the ordered schema definitions using the same migration body,
/// without contacting MongoDB. The descriptor hash participates in the
/// immutable manifest checksum, together with its ordered prerequisites.
pub async fn describe(future: impl std::future::Future<Output = Result<()>>) -> Result<[u8; 32]> {
    DEFINITION
        .scope(RefCell::new(Sha256::new()), async {
            future.await?;
            Ok(DEFINITION.with(|digest| digest.borrow().clone().finalize().into()))
        })
        .await
}
pub fn describing() -> bool {
    DEFINITION.try_with(|_| ()).is_ok()
}
pub(super) fn record(descriptor: Document) -> mongodb::error::Result<()> {
    let bytes =
        mongodb::bson::serialize_to_vec(&descriptor).map_err(mongodb::error::Error::custom)?;
    DEFINITION.with(|digest| {
        let mut digest = digest.borrow_mut();
        digest.update((bytes.len() as u64).to_be_bytes());
        digest.update(bytes);
    });
    Ok(())
}

pub fn inspecting() -> bool {
    describing() || INSPECTION.try_with(|_| ()).is_ok()
}
pub(super) fn missing() {
    INSPECTION.with(|ready| ready.set(false));
}
pub async fn inspect(future: impl std::future::Future<Output = Result<()>>) -> Result<bool> {
    INSPECTION
        .scope(Cell::new(true), async {
            future.await?;
            Ok(INSPECTION.with(Cell::get))
        })
        .await
}
// formal: no decision — Project the MongoDB driver's command-code variant.
fn command_code(error: &mongodb::error::Error) -> Option<i32> {
    match error.kind.as_ref() {
        mongodb::error::ErrorKind::Command(command) => Some(command.code),
        _ => None,
    }
}
fn invalid(message: &'static str) -> mongodb::error::Error {
    mongodb::error::Error::custom(message)
}

fn matches(expected: &IndexModel, present: &IndexModel) -> bool {
    let expected_options = expected.options.clone().unwrap_or_default();
    let options = present.options.clone().unwrap_or_default();
    let keys_match = if expected.keys.values().any(is_text_key) {
        matches_text_index(&expected.keys, &present.keys, &expected_options, &options)
    } else {
        expected.keys.iter().eq(present.keys.iter())
    };
    keys_match
        && index_options_match(index_fields(&expected_options), index_fields(&options))
        && expected_options.partial_filter_expression == options.partial_filter_expression
}

// formal: no decision — Project index option fields and the duration components.
fn index_fields(options: &IndexOptions) -> IndexFields<'_> {
    IndexFields {
        name: options.name.as_deref(),
        unique: options.unique,
        sparse: options.sparse,
        hidden: options.hidden,
        expire_after: options
            .expire_after
            .map(|duration| (duration.as_secs(), duration.subsec_nanos())),
        collation_present: options.collation.is_some(),
    }
}

// formal: core — Project the driver's text and match the exact text-index sentinel. | schema_rules::text_index_key
fn is_text_key(value: &Bson) -> bool {
    text_index_key(value.as_str())
}

fn matches_text_index(
    expected: &Document,
    present: &Document,
    expected_options: &IndexOptions,
    options: &IndexOptions,
) -> bool {
    // MongoDB reports the physical text key in listIndexes. The logical
    // field names and their effective weights are in the weights document.
    let mut keys = Document::new();
    let mut weights = expected_options.weights.clone().unwrap_or_default();
    for (field, kind) in expected {
        if is_text_key(kind) {
            if !keys.contains_key("_fts") {
                keys.extend(doc! {"_fts":"text", "_ftsx":1});
            }
            if !weights.contains_key(field) {
                weights.insert(field, 1);
            }
        } else {
            keys.insert(field, kind.clone());
        }
    }
    let text_version = |options: &IndexOptions| {
        options
            .text_index_version
            .as_ref()
            .and_then(|version| mongodb::bson::serialize_to_bson(version).ok())
    };
    keys.iter().eq(present.iter())
        && options.weights.as_ref().is_some_and(|actual| {
            actual.len() == weights.len()
                && weights
                    .iter()
                    .all(|(field, weight)| actual.get(field) == Some(weight))
        })
        && text_language_matches(
            expected_options.default_language.as_deref(),
            options.default_language.as_deref(),
            "english",
        )
        && text_language_matches(
            expected_options.language_override.as_deref(),
            options.language_override.as_deref(),
            "language",
        )
        && text_version(options) == Some(text_version(expected_options).unwrap_or(Bson::Int32(3)))
}
// formal: core — Use the explicit naming decision before encoding a default index name. | schema_rules::needs_schema_name
fn normalize_names(models: &mut [IndexModel]) {
    for index in models {
        let options = index.options.get_or_insert_with(IndexOptions::default);
        if needs_schema_name(options.name.as_deref()) {
            options.name = Some(
                index
                    .keys
                    .iter()
                    .map(|(name, direction)| match direction {
                        Bson::String(direction) => format!("{name}_{direction}"),
                        _ => format!("{name}_{direction}"),
                    })
                    .collect::<Vec<_>>()
                    .join("_"),
            );
        }
    }
}
pub async fn indexes(
    db: &Database,
    name: &str,
    models: Vec<IndexModel>,
) -> mongodb::error::Result<()> {
    if models.is_empty() {
        return Ok(());
    }
    let mut models = models;
    normalize_names(&mut models);
    let descriptor = doc! {"createIndexes":name,"indexes":mongodb::bson::serialize_to_bson(&models).map_err(mongodb::error::Error::custom)?};
    let mode = schema_mode(describing(), inspecting());
    if mode == SchemaMode::Describe {
        return record(descriptor);
    }
    let rows = db.collection::<Document>(name);
    if mode == SchemaMode::Inspect {
        let actual: Vec<IndexModel> = match rows.list_indexes().max_time(IO).await {
            Ok(cursor) => cursor.try_collect().await?,
            Err(error) if namespace_missing(command_code(&error)) => {
                missing();
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        for index in models {
            if actual.iter().any(|present| matches(&index, present)) {
                continue;
            }
            let name = index.options.as_ref().and_then(|o| o.name.as_deref());
            if actual.iter().any(|present| {
                present.keys.iter().eq(index.keys.iter())
                    || same_index_name(
                        name,
                        present.options.as_ref().and_then(|o| o.name.as_deref()),
                    )
            }) {
                return Err(invalid("migration index definition drift"));
            }
            missing();
        }
        return Ok(());
    }
    effect(db, descriptor, async {
        rows.create_indexes(models.clone())
            .write_concern(majority())
            .await
    })
    .await?;
    if effects::active() {
        let actual: Vec<IndexModel> = rows
            .list_indexes()
            .max_time(IO)
            .await?
            .try_collect()
            .await?;
        if !models
            .iter()
            .all(|expected| actual.iter().any(|present| matches(expected, present)))
        {
            return Err(invalid("migration index postcondition unavailable"));
        }
        effects::check_fence().await?;
    }
    Ok(())
}

fn majority() -> WriteConcern {
    WriteConcern::builder().w(Acknowledgment::Majority).build()
}
/// Check a version marker before schema effects. Older recognized versions may
/// be converged; malformed and unsupported versions refuse before dispatch.
pub async fn marker(
    db: &Database,
    collection: &str,
    id: &str,
    field: &str,
    versions: &[i32],
    current: i32,
) -> mongodb::error::Result<bool> {
    marker_with_fields(db, collection, id, field, versions, current, doc! {}).await
}
// formal: core — Carry the exact selector, recognized versions and fields into the marker effect. | schema_rules::version_marker_plan
pub async fn marker_with_fields(
    db: &Database,
    collection: &str,
    id: &str,
    field: &str,
    versions: &[i32],
    current: i32,
    fields: Document,
) -> mongodb::error::Result<bool> {
    apply_marker_plan(
        db,
        version_marker_plan(collection, id, field, versions, current, fields, false),
    )
    .await
}
// formal: core — Carry the strict Int32 version policy into the marker effect. | schema_rules::version_marker_plan
pub async fn marker_int32(
    db: &Database,
    collection: &str,
    id: &str,
    field: &str,
    versions: &[i32],
    current: i32,
) -> mongodb::error::Result<bool> {
    apply_marker_plan(
        db,
        version_marker_plan(collection, id, field, versions, current, doc! {}, true),
    )
    .await
}
// formal: no decision — Forward the checked marker plan into the existing effect.
async fn apply_marker_plan(
    db: &Database,
    plan: crate::schema_rules::MarkerPlan<'_, Document>,
) -> mongodb::error::Result<bool> {
    marker_impl(
        db,
        plan.collection,
        plan.id,
        plan.field,
        plan.recognized,
        plan.target,
        plan.additional_fields,
        plan.strict_int32,
    )
    .await
}
// formal: blocked — Inspect the stored marker and record its schema descriptor or convergence readiness. | migration_marker_checks_typed_versions
#[allow(clippy::too_many_arguments)]
async fn marker_impl(
    db: &Database,
    collection: &str,
    id: &str,
    field: &str,
    versions: &[i32],
    current: i32,
    fields: Document,
    strict_int32: bool,
) -> mongodb::error::Result<bool> {
    if describing() {
        record(
            doc! {"schema_marker":collection,"id":id,"field":field,"accepted":versions.to_vec(),"current":current,"fields":fields,"strict_int32":strict_int32},
        )?;
        return Ok(false);
    }
    let row = db
        .collection::<Document>(collection)
        .find_one(doc! {"_id":id})
        .read_concern(ReadConcern::majority())
        .max_time(IO)
        .await?;
    let observation = row.as_ref().map(|row| {
        (
            fields
                .iter()
                .all(|(key, value)| row.get(key) == Some(value)),
            row.get_i32(field).ok(),
            row.get_i64(field).ok(),
        )
    });
    let ready =
        crate::marker_version::check_marker_version(observation, strict_int32, versions, current)
            .map_err(invalid)?;
    if inspecting() && !ready {
        missing();
    }
    Ok(ready)
}
/// The caller supplies the exact update and its postcondition independently.
// formal: core — Apply the checked update cardinality and preserve the upsert flag. | schema_rules::migration_update
pub async fn update(
    db: &Database,
    collection: &str,
    filter: Document,
    change: Document,
    upsert: bool,
    many: bool,
) -> mongodb::error::Result<()> {
    let descriptor = doc! {"update":collection,"updates":[{"q":filter.clone(),"u":change.clone(),"upsert":upsert,"multi":many}]};
    if describing() {
        return record(descriptor);
    }
    if inspecting() {
        return Ok(());
    }
    let rows = db.collection::<Document>(collection);
    let plan = migration_update(many, upsert);
    effect(db, descriptor, async {
        match plan {
            UpdatePlan::Many { upsert } => {
                rows.update_many(filter, change)
                    .upsert(upsert)
                    .write_concern(majority())
                    .await
            }
            UpdatePlan::One { upsert } => {
                rows.update_one(filter, change)
                    .upsert(upsert)
                    .write_concern(majority())
                    .await
            }
        }
    })
    .await?;
    Ok(())
}
// formal: core — Mark inspection incomplete when the original query returns a row. | schema_rules::schema_absence_failed
pub async fn absent(
    db: &Database,
    collection: &str,
    filter: Document,
) -> mongodb::error::Result<()> {
    if describing() {
        return record(doc! {"absent":collection,"filter":filter});
    }
    if inspecting() {
        let observation = db
            .collection::<Document>(collection)
            .find_one(filter)
            .read_concern(ReadConcern::majority())
            .max_time(IO)
            .await?;
        if schema_absence_failed(observation.as_ref()) {
            missing();
        }
    }
    Ok(())
}

pub async fn exact_indexes(
    db: &Database,
    name: &str,
    mut required: Vec<IndexModel>,
    valid: impl Fn(&[IndexModel]) -> bool,
) -> mongodb::error::Result<()> {
    normalize_names(&mut required);
    if describing() {
        return record(
            doc! {"exact_indexes":name,"required":mongodb::bson::serialize_to_bson(&required).map_err(mongodb::error::Error::custom)?},
        );
    }
    let mode = schema_mode(false, inspecting());
    let actual: Vec<IndexModel> = match db
        .collection::<Document>(name)
        .list_indexes()
        .max_time(IO)
        .await
    {
        Ok(cursor) => cursor.try_collect().await?,
        Err(error)
            if inspecting()
                && matches!(error.kind.as_ref(), mongodb::error::ErrorKind::Command(command) if command.code==26) =>
        {
            missing();
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    match exact_index_action(valid(&actual), mode) {
        ExactIndexAction::Accepted => Ok(()),
        ExactIndexAction::InspectPredecessor => {
            let mut completed = actual.clone();
            for index in required {
                if !actual
                    .iter()
                    .any(|present| present.keys.iter().eq(index.keys.iter()))
                {
                    completed.push(index);
                }
            }
            schema_inspection_missing(valid(&completed)).map_err(invalid)?;
            missing();
            Ok(())
        }
        ExactIndexAction::Refuse => Err(invalid("migration index inventory drift")),
    }
}

/// Reject legacy schema markers from a newer or different schema before
/// installing any shared marker validator.
// formal: core — Read unsupported marker history and reject an observed row. | schema_rules::check_marker_history
pub async fn marker_history(
    db: &Database,
    collection: &str,
    allowed: Vec<Document>,
) -> mongodb::error::Result<()> {
    let filter = doc! {"$nor":allowed};
    if describing() {
        return record(doc! {"marker_history":collection,"filter":filter});
    }
    let observation = db
        .collection::<Document>(collection)
        .find_one(filter)
        .read_concern(ReadConcern::majority())
        .max_time(IO)
        .await?;
    check_marker_history(observation.as_ref()).map_err(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_mongodb_text_index_inventory_and_rejects_drift() {
        let expected = IndexModel::builder()
            .keys(doc! {"visibility": 1, "name": "text", "description": "text", "updated_at": -1})
            .options(
                IndexOptions::builder()
                    .name("marketplace_text".to_owned())
                    .build(),
            )
            .build();
        let metadata = doc! {
            "key": {"visibility": 1, "_fts": "text", "_ftsx": 1, "updated_at": -1},
            "name": "marketplace_text", "v": 2,
            "weights": {"description": 1, "name": 1},
            "default_language": "english", "language_override": "language", "textIndexVersion": 3,
        };
        let check = |metadata| {
            let present = mongodb::bson::deserialize_from_document(metadata).unwrap();
            matches(&expected, &present)
        };
        assert!(check(metadata.clone()));
        for (field, value) in [
            (
                "weights",
                Bson::Document(doc! {"description": 1, "name": 5}),
            ),
            ("weights", Bson::Document(doc! {"title": 1, "name": 1})),
            ("default_language", Bson::String("french".into())),
            ("language_override", Bson::String("locale".into())),
            ("textIndexVersion", Bson::Int32(2)),
        ] {
            let mut drifted = metadata.clone();
            drifted.insert(field, value);
            assert!(!check(drifted), "{field}");
        }
        let mut drifted = metadata;
        drifted
            .get_document_mut("key")
            .unwrap()
            .insert("updated_at", 1);
        assert!(!check(drifted));
    }
}
