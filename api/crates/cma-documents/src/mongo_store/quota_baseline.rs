//! One-way, resumable baseline import. Never inventories object storage itself.
use super::quota::*;
use crate::document_artifacts::*;
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    Database,
};
use serde::Deserialize;
use std::collections::BTreeMap;

pub(super) use crate::rules::MAX_BASELINE_OBJECTS;
pub use crate::rules::MAX_MANIFEST_BYTES;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    pub schema_version: u32,
    pub activation_id: String,
    pub complete_storage_inventory: bool,
    pub writers_drained: bool,
    pub objects: Vec<DocumentSourceReservation>,
}

pub struct Inventory {
    pub digest: String,
    pub activation: String,
    objects: BTreeMap<String, DocumentSourceReservation>,
    documents: BTreeMap<String, Document>,
    owners: BTreeMap<String, Document>,
}
impl Inventory {
    // formal: blocked — Serde JSON decodes the manifest. BTreeMap::insert identifies the first composite owner/document key and duplicate object keys. owner_admission binds both first-document detection and owner grouping to the same source. baseline_owner_delta projects the exact next counters. | baseline_owner_delta_boundary
    pub fn parse(bytes: &[u8]) -> Result<Self, DocumentError> {
        crate::rules::manifest_length(bytes.len())?;
        let manifest: Manifest =
            serde_json::from_slice(bytes).map_err(|_| DocumentError::Invalid)?;
        crate::rules::manifest_admission(
            manifest.schema_version,
            manifest.complete_storage_inventory,
            manifest.writers_drained,
            manifest.activation_id.as_bytes(),
            manifest.objects.len(),
        )?;
        let mut objects = BTreeMap::new();
        let mut documents = BTreeMap::new();
        let mut usage = BTreeMap::<String, [u64; 3]>::new();
        for source in manifest.objects {
            source.validate()?;
            crate::rules::baseline_duplicate(
                objects
                    .insert(source.object_key(), source.clone())
                    .is_some(),
            )?;
            let identity = crate::rules::mongo_quota::owner_admission(&source);
            let document = document_charge_row(identity.owner, identity.document);
            let new_document = documents
                .insert(
                    document
                        .get_str("_id")
                        .map_err(|_| DocumentError::Corrupt)?
                        .into(),
                    document,
                )
                .is_none();
            let used = usage.entry(identity.owner.to_owned()).or_default();
            *used = crate::rules::baseline_owner_delta(*used, source.bytes, new_document)?;
        }
        let owners = usage.into_iter().map(|(hash, [documents, bytes, objects])| {
            let id = owner_id(&hash);
            (id.clone(), doc! {"_id": id, "document_schema_version": 1_i64, "kind": "owner", "fence": 0_i64,
                "documents": documents as i64, "bytes": bytes as i64, "objects": objects as i64})
        }).collect();
        Ok(Self {
            digest: digest(bytes),
            activation: manifest.activation_id,
            objects,
            documents,
            owners,
        })
    }

    // formal: core — Pass inventory cardinalities bounded by Inventory::parse. | rules::inventory_rows
    pub fn row_count(&self) -> usize {
        crate::rules::inventory_rows(self.objects.len(), self.documents.len(), self.owners.len())
    }

    /// Check every referenced revision, including attribution/key/size. Orphans
    /// have no Mongo reference; the storage owner's complete inventory attests them.
    // formal: blocked — MongoDB Collection::find and Cursor::try_next supply the next retained document. baseline_scan_next advances and admits only the bounded prefix before check_reference reads BSON.
    async fn check_references(&self, database: &Database) -> Result<(), DocumentError> {
        let mut cursor = database
            .collection::<Document>(super::COLLECTION)
            .find(doc! {})
            .projection(
                doc! {"owner_subject": 1, "document_schema_version": 1, "record.metadata.id": 1,
                "record.metadata.owner_subject": 1, "record.revisions.object_key": 1,
                "record.revisions.metadata.sha256": 1, "record.revisions.metadata.size_bytes": 1, "deletion": 1, "audit": 1, "audit_owner_subject": 1},
            )
            .limit(MAX_BASELINE_OBJECTS as i64 + 1)
            .batch_size(16)
            .max_time(IO)
            .await
            .map_err(unavailable)?;
        let mut count = 0;
        while let Some(row) = cursor.try_next().await.map_err(unavailable)? {
            count = crate::rules::baseline_scan_next(count)?;
            self.check_reference(&row)?;
        }
        Ok(())
    }

    // formal: blocked — BSON Document getters and the tombstone decoder supply retained source history. BTreeMap::get supplies the observed inventory entry to baseline_source for an exact reservation check.
    fn check_reference(&self, row: &Document) -> Result<(), DocumentError> {
        let corrupt = |_| DocumentError::Corrupt;
        let tombstone = super::deletion::decode(row).map(|value| value.is_some());
        if !crate::rules::baseline_reference_required(tombstone)? {
            return Ok(());
        }
        let version = row.get_i64("document_schema_version").ok();
        crate::rules::baseline_history(version, 1)?;
        let record = row.get_document("record").map_err(corrupt)?;
        let meta = record.get_document("metadata").map_err(corrupt)?;
        let owner = row.get_str("owner_subject").map_err(corrupt)?;
        let id = row.get_str("_id").map_err(corrupt)?;
        crate::rules::baseline_reference_identity(
            owner,
            id,
            meta.get_str("owner_subject").ok(),
            meta.get_str("id").ok(),
        )?;
        let revisions = record.get_array("revisions").map_err(corrupt)?;
        crate::rules::baseline_history(version, revisions.len())?;
        for revision in revisions {
            let revision = revision.as_document().ok_or(DocumentError::Corrupt)?;
            let metadata = revision.get_document("metadata").map_err(corrupt)?;
            let source = DocumentSourceReservation {
                owner_hash: digest(owner.as_bytes()),
                document_id: id.into(),
                sha256: metadata.get_str("sha256").map_err(corrupt)?.into(),
                bytes: number(metadata, "size_bytes")?,
            };
            source.validate()?;
            let expected = source.object_key();
            crate::rules::baseline_source(
                &source,
                revision.get_str("object_key").ok(),
                &expected,
                self.objects.get(&expected),
            )?;
        }
        Ok(())
    }
}

// formal: core — Check the activation UUID bytes. | rules::activation_id
pub fn valid_activation(id: &str) -> bool {
    crate::rules::activation_id(id.as_bytes())
}

impl MongoDocumentQuotaStore {
    // formal: blocked — MongoDB find_one supplies the activation and occupancy. The $setOnInsert upsert leaves a competing activation unchanged. baseline_empty_ledger and baseline_activation_identity check admission and readback.
    pub async fn prepare(&self, activation: &str) -> Result<(), DocumentError> {
        if !valid_activation(activation) {
            return Err(DocumentError::Invalid);
        }
        if let Some(state) = self
            .rows
            .find_one(doc! {"_id": STATE})
            .max_time(IO)
            .await
            .map_err(unavailable)?
        {
            return check_activation(&state, activation);
        }
        let existing = self
            .rows
            .find_one(doc! {})
            .projection(doc! {"_id": 1})
            .max_time(IO)
            .await
            .map_err(unavailable)?
            .is_some();
        crate::rules::baseline_empty_ledger(existing)?;
        let state = doc! {"_id": STATE, "document_schema_version": 1_i64, "kind": "activation", "phase": "preparing", "activation_id": activation};
        self.rows
            .update_one(doc! {"_id": STATE}, doc! {"$setOnInsert": state})
            .upsert(true)
            .await
            .map_err(unavailable)?;
        let state = self
            .rows
            .find_one(doc! {"_id": STATE})
            .max_time(IO)
            .await
            .map_err(unavailable)?
            .ok_or(DocumentError::Unavailable)?;
        check_activation(&state, activation)
    }

    // formal: blocked — MongoDB find_one, update_one and count_documents supply the activation, CAS counts and row total. BTreeMap::values produces each sorted row group. baseline_selectors binds the activation, inventory, row limit and phases. The inventory rules check admission, progress and promotion prerequisites.
    pub async fn install(
        &self,
        database: &Database,
        inventory: &Inventory,
        apply: bool,
    ) -> Result<(), DocumentError> {
        let state = self
            .rows
            .find_one(doc! {"_id": STATE})
            .max_time(IO)
            .await
            .map_err(unavailable)?
            .ok_or(DocumentError::Unavailable)?;
        check_activation(&state, &inventory.activation)?;
        crate::rules::stored_inventory_binding(
            state.contains_key("inventory_sha256"),
            state.get_str("inventory_sha256").ok(),
            &inventory.digest,
        )?;
        use crate::rules::InventoryInstall;
        let plan = crate::rules::inventory_install(ready(&state), apply);
        if plan == InventoryInstall::Ready {
            return Ok(());
        }
        inventory.check_references(database).await?;
        if plan == InventoryInstall::ValidateOnly {
            return Ok(());
        }
        let selectors = crate::rules::mongo_records::baseline_selectors(
            &inventory.activation, &inventory.digest, inventory.row_count(),
        );
        let bound = self.rows.update_one(doc! {"_id": selectors.id, "phase": selectors.pending_phase, "activation_id": selectors.activation,
            "$or": [{"inventory_sha256": {"$exists": selectors.inventory_exists}}, {"inventory_sha256": selectors.inventory}]},
            doc! {"$set": {"inventory_sha256": selectors.inventory}}).await.map_err(unavailable)?;
        crate::rules::baseline_activation_write(bound.matched_count)?;
        let cursor = if state.contains_key("next_row") {
            Some(number(&state, "next_row")? as usize)
        } else {
            None
        };
        let start = crate::rules::baseline_resume(cursor, inventory.row_count())?;
        let rows = inventory
            .owners
            .values()
            .chain(inventory.documents.values())
            .cloned()
            .map(Ok)
            .chain(inventory.objects.values().map(object_row));
        for (position, row) in rows.enumerate().skip(start) {
            self.install_row(row?).await?;
            // Resumes after a bounded command timeout; never marks a row before
            // its majority write/readback, never overwrites an installed row.
            if let Some(installed) =
                crate::rules::baseline_checkpoint_position(position, inventory.row_count())
            {
                let progress = self.rows.update_one(doc! {"_id": selectors.id, "phase": selectors.pending_phase, "inventory_sha256": selectors.inventory},
                    doc! {"$max": {"next_row": installed as i64}}).await.map_err(unavailable)?;
                crate::rules::baseline_activation_write(progress.matched_count)?;
            }
        }
        let count = self
            .rows
            .count_documents(doc! {})
            .limit(selectors.count_limit)
            .max_time(IO)
            .await
            .map_err(unavailable)?;
        crate::rules::baseline_row_count(count, inventory.row_count() as u64)?;
        inventory.check_references(database).await?;
        let result = self.rows.update_one(doc! {"_id": selectors.id, "phase": selectors.pending_phase, "activation_id": selectors.activation, "inventory_sha256": selectors.inventory},
            doc! {"$set": {"phase": selectors.ready_phase, "baseline_rows": selectors.complete_rows, "next_row": selectors.complete_rows}}).await.map_err(unavailable)?;
        crate::rules::baseline_activation_write(result.matched_count)
    }

    // formal: blocked — MongoDB update_one inserts the BSON row if absent and find_one supplies the stored row for exact BSON equality before baseline_row_readback.
    async fn install_row(&self, row: Document) -> Result<(), DocumentError> {
        let id = row.get_str("_id").map_err(|_| DocumentError::Corrupt)?;
        self.rows
            .update_one(doc! {"_id": id}, doc! {"$setOnInsert": &row})
            .upsert(true)
            .await
            .map_err(unavailable)?;
        let actual = self
            .rows
            .find_one(doc! {"_id": id})
            .max_time(IO)
            .await
            .map_err(unavailable)?;
        crate::rules::baseline_row_readback(actual.as_ref() == Some(&row))
    }
}

// formal: blocked — BSON Document::get_str supplies the persisted activation and validate_row checks its schema before comparison.
fn check_activation(state: &Document, activation: &str) -> Result<(), DocumentError> {
    validate_row(state, "activation")?;
    crate::rules::baseline_activation_identity(
        state.get_str("activation_id").ok(),
        state.get_str("phase").ok(),
        activation,
    )
}
