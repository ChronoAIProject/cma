//! Durable authority for credential-free runtime preparation and atomic ownership.

use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{WarmSandbox, WarmSandboxState};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::IndexOptions;
use mongodb::{Collection, IndexModel};

use super::sandbox_mongo::{
    read_record, record_bson, signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
};

mod admission;
mod adoption;
#[cfg(test)]
mod hierarchy;
pub(super) use adoption::{adopt_agent, adopt_workspace};
#[cfg(test)]
mod planning;
mod retirement;
mod work;
pub(super) use admission::claim_ready;
pub(crate) use work::WarmSandboxClaim;

use super::native_prepared::{
    exact_settlement_cas, non_int_marker_filter, RETIREMENT_SETTLED_FIELD,
    RETIREMENT_SETTLED_VERSION,
};

pub(super) struct WarmRetirementRow {
    pub(super) warm: WarmSandbox,
    pub(super) backfill_cas: Option<Document>,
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
    collection
        .create_indexes([
            IndexModel::builder()
                .keys(doc! { "profile_id": 1, "state": 1, "_id": 1 })
                .build(),
            IndexModel::builder()
                .keys(doc! { "state": 1, "check_after": 1, "lease_until": 1 })
                .build(),
            IndexModel::builder()
                .keys(doc! { RETIREMENT_SETTLED_FIELD: 1, "state": 1, "record.state": 1 })
                .build(),
            partial(
                doc! { RETIREMENT_SETTLED_FIELD: 1 },
                non_int_marker_filter(),
                Some("retirement_settled_non_int_numeric"),
            ),
            partial(
                doc! { "retirement_settled.0": 1 },
                doc! { "retirement_settled.0": { "$exists": true } },
                None,
            ),
            partial(
                doc! { "state.0": 1 },
                doc! { "state.0": { "$exists": true } },
                None,
            ),
            partial(
                doc! { "record.state.0": 1 },
                doc! { "record.state.0": { "$exists": true } },
                None,
            ),
        ])
        .await
        .map(|_| ())
        .map_err(|error| layer2_core::StoreError::Unavailable(error.to_string()))
}

fn is_terminal(state: WarmSandboxState) -> bool {
    matches!(state, WarmSandboxState::Claimed | WarmSandboxState::Retired)
}

fn core_document(record: &WarmSandbox) -> Result<Document, SandboxStoreError> {
    record.validate()?;
    Ok(doc! {
        "_id": record.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "profile_id": record.plan.profile.id.as_str(),
        "state": state(record.state)?,
        "revision": signed(record.revision, "warm Sandbox revision").map_err(SandboxStoreError::Corrupt)?,
        "record": record_bson(record).map_err(SandboxStoreError::Corrupt)?,
    })
}

pub(super) fn document(record: &WarmSandbox) -> Result<Document, SandboxStoreError> {
    let mut value = core_document(record)?;
    if is_terminal(record.state) {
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
        Some(_) => Err(SandboxStoreError::Corrupt(
            "warm Sandbox has invalid retirement settlement marker".into(),
        )),
    }
}

pub(super) fn read(document: &Document) -> Result<WarmSandbox, SandboxStoreError> {
    let record: WarmSandbox = read_record(document).map_err(SandboxStoreError::Corrupt)?;
    record.validate()?;
    let expected = core_document(&record)?;
    if expected
        .iter()
        .any(|(key, value)| document.get(key) != Some(value))
    {
        return Err(SandboxStoreError::Corrupt(
            "warm Sandbox query fields disagree with record".into(),
        ));
    }
    validate_settlement_marker(document, record.state)?;
    Ok(record)
}

pub(super) fn inspect_for_retirement(
    document: &Document,
) -> Result<WarmRetirementRow, SandboxStoreError> {
    let record = read(document)?;
    let backfill_cas = (is_terminal(record.state)
        && document.get(RETIREMENT_SETTLED_FIELD)
            != Some(&Bson::Int32(RETIREMENT_SETTLED_VERSION)))
    .then(|| exact_settlement_cas(core_document(&record)?, document, &[]))
    .transpose()?;
    Ok(WarmRetirementRow {
        warm: record,
        backfill_cas,
    })
}

fn state(value: WarmSandboxState) -> Result<Bson, SandboxStoreError> {
    record_bson(&value).map_err(SandboxStoreError::Corrupt)
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

impl MongoSandboxStore {
    pub(super) fn hold_corrupt_reservation(
        &self,
        collection: &Collection<Document>,
        id: &SandboxId,
        error: &SandboxStoreError,
    ) -> bool {
        if !self.startup_document_containment || !matches!(error, SandboxStoreError::Corrupt(_)) {
            return false;
        }
        super::schema::log_held_document(collection.name(), Some(&Bson::String(id.to_string())));
        true
    }

    pub(crate) async fn warm_sandbox(
        &self,
        id: &SandboxId,
    ) -> Result<Option<WarmSandbox>, SandboxStoreError> {
        self.warm_sandboxes
            .find_one(doc! { "_id": id.as_str() })
            .await
            .map_err(unavailable)?
            .as_ref()
            .map(read)
            .transpose()
    }
}
