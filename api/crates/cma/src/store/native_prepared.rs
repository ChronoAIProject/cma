//! Separate durable authority for a bounded native, credential-free hierarchy pool.

use super::sandbox_mongo::{
    read_record, record_bson, signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
};
use layer2_core::sandbox::{SandboxStoreError, WarmSandbox, WarmSandboxState};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::IndexOptions;
use mongodb::{Collection, IndexModel};

mod admission;
mod adoption;
mod agent_open_ready;
mod agent_replay;
pub(in crate::store) use agent_open_ready::open_ready_proof_revision;
mod authority;
mod machine_origin;
mod model;
pub(super) use machine_origin::verify_machine_origin;
mod planning;
#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
pub(crate) use tests::machine_tests::admit_machine_for_pointer_fixture;
mod tools;
mod work;
mod workspace_proof;
pub(super) use admission::{claim_ready, ClaimOutcome};
pub(super) use adoption::{
    adopt_agent, adopt_workspace, completed_installation_digest, completed_workspace,
};
pub(super) use agent_replay::replay_proof_revision;
pub(crate) use model::NativePreparedPlan;
use model::Record;
#[cfg(test)]
pub(super) use tools::prepared_conversation;
pub(super) use tools::prepared_conversation_transaction;
pub(crate) use work::NativePreparedClaim;
pub(crate) use workspace_proof::NativePreparedWorkspaceProof;

pub(super) const COLLECTION: &str = "native_prepared_sandboxes";
pub(super) const RETIREMENT_SETTLED_FIELD: &str = "retirement_settled";
/// Versioned proof that a terminal `Claimed` or `Retired` reservation passed
/// full `Record::validate()` (including ownership profiles and native cleanup)
/// before being persisted or backfilled. Bump this version whenever stricter
/// settlement validation would invalidate previously marked rows.
pub(super) const RETIREMENT_SETTLED_VERSION: i32 = 1;

pub(super) struct PreparedRetirementRow {
    pub(super) unowned: Option<WarmSandbox>,
    pub(super) backfill_cas: Option<Document>,
}

pub(super) fn non_int_marker_filter() -> Document {
    doc! {
        "$or": [
            { RETIREMENT_SETTLED_FIELD: { "$type": "long" } },
            { RETIREMENT_SETTLED_FIELD: { "$type": "double" } },
            { RETIREMENT_SETTLED_FIELD: { "$type": "decimal" } },
        ]
    }
}

pub(super) async fn ensure_indexes(
    collection: &Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    let partial = |keys: Document, filter: Document, name: Option<&str>| {
        let mut opts = IndexOptions::builder()
            .partial_filter_expression(filter)
            .build();
        opts.name = name.map(str::to_owned);
        IndexModel::builder().keys(keys).options(opts).build()
    };
    crate::store::schema::startup_indexes(
        collection,
        [
            IndexModel::builder()
                .keys(doc! {"kind":1,"state":1,"check_after":1,"lease_until":1})
                .build(),
            IndexModel::builder()
                .keys(doc! {
                    "kind": 1,
                    RETIREMENT_SETTLED_FIELD: 1,
                    "state": 1,
                    "record.payload.state": 1,
                })
                .build(),
            partial(
                doc! { RETIREMENT_SETTLED_FIELD: 1 },
                non_int_marker_filter(),
                Some("retirement_settled_non_int_numeric"),
            ),
            partial(doc! {"kind.0":1}, doc! {"kind.0":{"$exists":true}}, None),
            partial(
                doc! {"retirement_settled.0":1},
                doc! {"retirement_settled.0":{"$exists":true}},
                None,
            ),
            partial(doc! {"state.0":1}, doc! {"state.0":{"$exists":true}}, None),
            partial(
                doc! {"record.payload.state.0":1},
                doc! {"record.payload.state.0":{"$exists":true}},
                None,
            ),
        ],
    )
    .await
    .map(|_| ())
    .map_err(|e| layer2_core::StoreError::Unavailable(e.to_string()))
}

fn is_terminal(state: WarmSandboxState) -> bool {
    matches!(state, WarmSandboxState::Claimed | WarmSandboxState::Retired)
}

fn core_document(record: &Record) -> Result<Document, SandboxStoreError> {
    record.validate()?;
    let mut value = doc! {
        "_id": record.payload.id.as_str(), "kind":"reservation",
        "document_schema_version":DOCUMENT_SCHEMA_VERSION,
        "state":record_bson(&record.payload.state).map_err(SandboxStoreError::Corrupt)?,
        "revision":signed(record.payload.revision,"native prepared revision").map_err(SandboxStoreError::Corrupt)?,
        "record":record_bson(record).map_err(SandboxStoreError::Corrupt)?,
    };
    if record.plan.machine() {
        value.insert("machine", true);
    }
    Ok(value)
}

fn document(record: &Record) -> Result<Document, SandboxStoreError> {
    let mut value = core_document(record)?;
    if is_terminal(record.payload.state) {
        value.insert(RETIREMENT_SETTLED_FIELD, RETIREMENT_SETTLED_VERSION);
    }
    Ok(value)
}

fn validate_settlement_marker(
    document: &Document,
    state: WarmSandboxState,
) -> Result<(), SandboxStoreError> {
    match document.get(RETIREMENT_SETTLED_FIELD) {
        None => Ok(()),
        Some(Bson::Int32(version))
            if *version == RETIREMENT_SETTLED_VERSION && is_terminal(state) =>
        {
            Ok(())
        }
        Some(_) => Err(model::corrupt("invalid retirement settlement marker")),
    }
}

fn read(document: &Document) -> Result<Record, SandboxStoreError> {
    read_with_workspace_proof(document).map(|(record, _)| record)
}

fn read_with_workspace_proof(
    document: &Document,
) -> Result<
    (
        Record,
        Option<workspace_proof::NativePreparedWorkspaceProof>,
    ),
    SandboxStoreError,
> {
    let record: Record = read_record(document).map_err(SandboxStoreError::Corrupt)?;
    let channel = match document.get("machine") {
        None | Some(Bson::Boolean(false)) => false,
        Some(Bson::Boolean(true)) => true,
        _ => return Err(model::corrupt("invalid preparation channel")),
    };
    if channel != record.plan.machine() {
        return Err(model::corrupt(
            "preparation channel disagrees with immutable plan",
        ));
    }
    let expected = core_document(&record)?;
    if expected
        .iter()
        .any(|(key, value)| document.get(key) != Some(value))
    {
        return Err(model::corrupt("query fields disagree with record"));
    }
    validate_settlement_marker(document, record.payload.state)?;
    let proof = workspace_proof::read(document, &record.payload)?;
    Ok((record, proof))
}

fn exact_bson_type(value: &Bson) -> Option<&'static str> {
    match value {
        Bson::String(_) => Some("string"),
        Bson::Int32(_) => Some("int"),
        Bson::Int64(_) => Some("long"),
        Bson::Boolean(_) => Some("bool"),
        Bson::Document(_) => Some("object"),
        _ => None,
    }
}

/// Build a compare-and-set filter pinned to `_id` that verifies the exact BSON
/// value and BSON type (rejecting array wrapping, numeric widening, or missing
/// vs null drift) of every validated field before stamping `retirement_settled`.
pub(super) fn exact_settlement_cas(
    core: Document,
    document: &Document,
    optional_fields: &[&str],
) -> Result<Document, SandboxStoreError> {
    let id = core
        .get("_id")
        .cloned()
        .ok_or_else(|| model::corrupt("missing _id for settlement CAS"))?;
    let mut exprs = Vec::new();
    for (field, value) in &core {
        let bson_type = exact_bson_type(value)
            .ok_or_else(|| model::corrupt("unsupported BSON type in settlement CAS"))?;
        let path = format!("${field}");
        exprs.push(doc! { "$eq": [&path, { "$literal": value.clone() }] });
        exprs.push(doc! { "$eq": [{ "$type": path }, bson_type] });
    }
    for &field in optional_fields {
        if core.contains_key(field) {
            continue;
        }
        let path = format!("${field}");
        match document.get(field) {
            Some(value) => {
                let bson_type = exact_bson_type(value)
                    .ok_or_else(|| model::corrupt("unsupported optional BSON type in CAS"))?;
                exprs.push(doc! { "$eq": [&path, { "$literal": value.clone() }] });
                exprs.push(doc! { "$eq": [{ "$type": path }, bson_type] });
            }
            None => {
                exprs.push(doc! { "$eq": [{ "$type": path }, "missing"] });
            }
        }
    }
    let marker_path = format!("${RETIREMENT_SETTLED_FIELD}");
    exprs.push(doc! { "$eq": [{ "$type": marker_path }, "missing"] });
    Ok(doc! {
        "_id": id,
        RETIREMENT_SETTLED_FIELD: { "$exists": false },
        "$expr": { "$and": exprs },
    })
}

/// Validate a prepared reservation for retirement and, when an unmarked legacy
/// terminal row passes full validation, return the exact compare-and-set filter
/// matching every validated field (identity, revision, channel, workspace proof,
/// and settlement payload).
pub(super) fn inspect_for_retirement(
    document: &Document,
) -> Result<PreparedRetirementRow, SandboxStoreError> {
    let record = read(document)?;
    let backfill_cas = (is_terminal(record.payload.state)
        && document.get(RETIREMENT_SETTLED_FIELD)
            != Some(&Bson::Int32(RETIREMENT_SETTLED_VERSION)))
    .then(|| {
        exact_settlement_cas(
            core_document(&record)?,
            document,
            &["machine", workspace_proof::FIELD],
        )
    })
    .transpose()?;
    Ok(PreparedRetirementRow {
        unowned: record.ownership.is_none().then_some(record.payload),
        backfill_cas,
    })
}

/// Consumed reservations retain historical payloads; ownership now lives in the
/// Sandbox aggregate. Retirement only considers still-unowned preparation work.
pub(super) fn unowned_for_retirement(
    document: &Document,
) -> Result<Option<WarmSandbox>, SandboxStoreError> {
    Ok(inspect_for_retirement(document)?.unowned)
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

impl MongoSandboxStore {
    async fn native_prepared_record(
        &self,
        id: &SandboxId,
    ) -> Result<Option<Record>, SandboxStoreError> {
        let mut filter = doc! {"_id":id.as_str()};
        if !self.startup_document_containment {
            filter.insert("kind", "reservation");
        }
        self.native_prepared
            .find_one(filter)
            .await
            .map_err(unavailable)?
            .as_ref()
            .map(read)
            .transpose()
    }

    /// Lifecycle uses this read to defer Agent admission until parent readiness.
    pub(crate) async fn consumed_native_prepared_for_sandbox(
        &self,
        id: &SandboxId,
    ) -> Result<Option<WarmSandbox>, SandboxStoreError> {
        Ok(self
            .native_prepared_record(id)
            .await?
            .filter(|r| r.ownership.is_some())
            .map(|r| r.payload))
    }
}
