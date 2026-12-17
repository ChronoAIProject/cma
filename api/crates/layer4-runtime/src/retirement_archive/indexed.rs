//! Held archival of exact indexed-store source columns. The caller must supply
//! a complete, audited selection and authoritative eligibility under writer
//! exclusion. This module never deactivates or restores active-store rows.
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

use super::{existing, invalid, record, storage_error, Archive, GroupProof, Receipt, Version};
use crate::failure::Result;
use crate::mutation_ledger::retirement_inventory::{BoundedRetirementEvidence, Context, SourceRow};
use crate::mutation_ledger::{Ledger, Mutation};

#[path = "indexed_verification.rs"]
pub(super) mod verification;

/// The caller retains this digest and original operation binding independently
/// of the archive. A receipt is evidence of a past effect, never a permit.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BoundedReceiptReference {
    pub(crate) archive_id: String,
    pub(crate) store_id: String,
    pub(crate) operation_id: String,
    pub(crate) active_revision: u64,
    pub(crate) sha256: String,
}

/// A publication prepared from a verified live receipt. Its reference can be
/// durably recorded by the caller before the archive transaction starts.
pub(crate) struct PreparedBoundedReceipt {
    reference: BoundedReceiptReference,
    mutation: Mutation,
    payload: Vec<u8>,
}

impl PreparedBoundedReceipt {
    pub(crate) fn reference(&self) -> &BoundedReceiptReference {
        &self.reference
    }
}

impl Archive {
    pub(crate) async fn prepare_bounded_retirement_evidence(
        &self,
        source: &Ledger,
        store_id: String,
        mutation: Mutation,
    ) -> Result<PreparedBoundedReceipt> {
        self.verify()?;
        if self.version != Version::Bounded {
            return Err(invalid());
        }
        let evidence = source
            .read_bounded_retirement_evidence(store_id.clone(), mutation.clone())
            .await?;
        let payload = evidence.encode()?;
        let reference = BoundedReceiptReference {
            archive_id: self.archive_id.clone(),
            store_id,
            operation_id: mutation.rt_op_id.clone(),
            active_revision: evidence.active_revision(),
            sha256: hash(&payload),
        };
        Ok(PreparedBoundedReceipt {
            reference,
            mutation,
            payload,
        })
    }

    /// The caller persists the prepared reference before invoking publication.
    /// If the reply is lost, read back using that reference even after eviction.
    pub(crate) async fn publish_bounded_retirement_evidence(
        &self,
        prepared: PreparedBoundedReceipt,
    ) -> Result<()> {
        self.verify()?;
        let PreparedBoundedReceipt {
            reference: expected,
            mutation,
            payload,
        } = prepared;
        if self.version != Version::Bounded || expected.archive_id != self.archive_id {
            return Err(invalid());
        }
        let directory = self.path.clone();
        self.storage
            .call(move |db| {
                let tx = db.transaction().map_err(|_| storage_error())?;
                let prior = bounded_payload(&tx, &expected.operation_id)?;
                if let Some((store, digest, bytes)) = prior {
                    if store != expected.store_id || digest != expected.sha256 || bytes != payload {
                        return Err(invalid());
                    }
                } else {
                    super::require_reserve(&directory, None)?;
                    tx.execute(
                        "INSERT INTO bounded_retirement_receipts VALUES (?,?,?,?)",
                        params![
                            expected.operation_id,
                            expected.store_id,
                            expected.sha256,
                            payload
                        ],
                    )
                    .map_err(|_| storage_error())?;
                }
                read_bounded(&tx, &expected, &mutation)?;
                tx.commit().map_err(|_| storage_error())?;
                read_bounded(db, &expected, &mutation)?;
                Ok(())
            })
            .await?;
        self.verify()?;
        Ok(())
    }

    pub(crate) async fn read_bounded_retirement_evidence(
        &self,
        reference: BoundedReceiptReference,
        mutation: Mutation,
    ) -> Result<BoundedRetirementEvidence> {
        self.verify()?;
        if self.version != Version::Bounded || reference.archive_id != self.archive_id {
            return Err(invalid());
        }
        let evidence = self
            .storage
            .call(move |db| {
                let tx = db.transaction().map_err(|_| invalid())?;
                let evidence = read_bounded(&tx, &reference, &mutation)?;
                tx.commit().map_err(|_| invalid())?;
                Ok(evidence)
            })
            .await?;
        self.verify()?;
        Ok(evidence)
    }

    pub(crate) async fn prepare_indexed(
        &self,
        proof: GroupProof,
        context: Context,
        mut read: impl FnMut(u32) -> Result<SourceRow> + Send + 'static,
    ) -> Result<Receipt> {
        self.verify()?;
        check(self.version, &proof)?;
        let context_bytes = context.encode(&self.config)?;
        let config = context.scoped_config(&self.config)?;
        let directory = self.path.clone();
        let anchor = self.anchor.clone();
        let version = self.version;
        let receipt = self.storage.call(move |db| {
            let tx = db.transaction().map_err(|_| storage_error())?;
            if let Some(receipt) = existing(&tx, &proof)? {
                verification::group(&tx, &config, &proof, &receipt, Some(&context))?;
                return Ok(receipt);
            }
            if version == Version::Collection {
                super::collection::require_selection(&tx, &config, &proof, context.revision()?)?;
            }
            super::require_reserve(&directory, anchor.as_deref())?;
            tx.execute("INSERT INTO retired_groups VALUES (?,?,?,?,1,0)",
                params![proof.key, proof.source_sha256, proof.observation_sha256, proof.records])
                .map_err(|_| storage_error())?;
            tx.execute("INSERT INTO indexed_contexts VALUES (?,?,?)",
                params![proof.key, hash(&context_bytes), context_bytes])
                .map_err(|_| storage_error())?;
            let mut source = Sha256::new();
            context.hash_into(&mut source);
            let mut bytes = context_bytes.len() as u64;
            let mut previous = None;
            let mut operations = 0;
            let mut authority = 0;
            for index in 0..proof.records {
                let row = read(index)?;
                let payload = row.encode(&config)?;
                let ordering = row.ordering();
                if previous.as_ref().is_some_and(|previous| previous >= &ordering)
                    || row.group()?.is_some_and(|group| group != proof.key) {
                    return Err(invalid());
                }
                previous = Some(ordering.clone());
                operations += u32::from(ordering.0 == 3);
                authority += u32::from(ordering.0 == 4);
                row.hash_into(&mut source);
                bytes = bytes.checked_add(payload.len() as u64).ok_or_else(invalid)?;
                tx.execute("INSERT INTO indexed_records VALUES (?,?,?,?,?,?)",
                    params![proof.key, ordering.0, ordering.1, ordering.2, hash(&payload), payload])
                    .map_err(|_| storage_error())?;
                for operation in row.operation_ids()? {
                    tx.execute("INSERT INTO retired_operations VALUES (?,?,?) ON CONFLICT DO NOTHING",
                        params![row.key().0, operation, proof.key]).map_err(|_| storage_error())?;
                    let owner: String = tx.query_row(
                        "SELECT group_key FROM retired_operations WHERE scope=? AND operation_id=?",
                        params![row.key().0, operation], |r| r.get(0)).map_err(|_| storage_error())?;
                    if owner != proof.key {
                        return Err(invalid());
                    }
                }
            }
            if operations == 0 || authority == 0 || format!("{:x}", source.finalize()) != proof.source_sha256 {
                return Err(invalid());
            }
            tx.execute("UPDATE retired_groups SET bytes=? WHERE group_key=?",
                params![i64::try_from(bytes).map_err(|_| invalid())?, proof.key])
                .map_err(|_| storage_error())?;
            let receipt = existing(&tx, &proof)?.ok_or_else(invalid)?;
            verification::group(&tx, &config, &proof, &receipt, Some(&context))?;
            tx.commit().map_err(|_| storage_error())?;
            Ok(receipt)
        }).await?;
        self.verify()?;
        Ok(receipt)
    }

    pub(crate) async fn verify_indexed(&self, proof: GroupProof) -> Result<Receipt> {
        self.verify()?;
        check(self.version, &proof)?;
        let config = self.config.clone();
        let receipt = self
            .storage
            .call(move |db| {
                // This inspection must return a nonmutating refusal inside
                // the worker, before Storage::call handles reserve release.
                let tx = db.transaction().map_err(|_| invalid())?;
                let receipt = existing(&tx, &proof)
                    .map_err(|_| invalid())?
                    .ok_or_else(invalid)?;
                verification::group(&tx, &config, &proof, &receipt, None).map_err(|_| invalid())?;
                tx.commit().map_err(|_| invalid())?;
                Ok(receipt)
            })
            .await?;
        self.verify()?;
        Ok(receipt)
    }

    /// Stream verified retained sources without collecting history in memory.
    /// This is inspection only: it never clears the pending hold or authorizes
    /// deactivation. Any captured selection/writer guard stays inside the worker
    /// until its admitted callback finishes, even if the awaiting task is lost.
    pub(crate) async fn visit_indexed_sources(
        &self,
        proof: GroupProof,
        mut inspect: impl FnMut(&Context, SourceRow) -> Result<()> + Send + 'static,
    ) -> Result<Receipt> {
        self.verify()?;
        check(self.version, &proof)?;
        let config = self.config.clone();
        let receipt = self
            .storage
            .call(move |db| {
                // Normalize every inspection/callback refusal before crossing
                // Storage::call: a read must never spend the archive reserve.
                let tx = db.transaction().map_err(|_| invalid())?;
                let receipt = existing(&tx, &proof)
                    .map_err(|_| invalid())?
                    .ok_or_else(invalid)?;
                verification::visit(&tx, &config, &proof, &receipt, &mut inspect)
                    .map_err(|_| invalid())?;
                tx.commit().map_err(|_| invalid())?;
                Ok(receipt)
            })
            .await?;
        self.verify()?;
        Ok(receipt)
    }
}

fn bounded_payload(
    db: &Connection,
    operation_id: &str,
) -> Result<Option<(String, String, Vec<u8>)>> {
    db.query_row(
        "SELECT store_id,sha256,CASE WHEN length(payload) BETWEEN 1 AND 4096 THEN payload END
         FROM bounded_retirement_receipts WHERE operation_id=?",
        [operation_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .optional()
    .map_err(|_| invalid())
}

fn read_bounded(
    db: &Connection,
    reference: &BoundedReceiptReference,
    mutation: &Mutation,
) -> Result<BoundedRetirementEvidence> {
    if reference.operation_id != mutation.rt_op_id || !record::digest(&reference.sha256) {
        return Err(invalid());
    }
    let (store, digest, payload) =
        bounded_payload(db, &reference.operation_id)?.ok_or_else(invalid)?;
    if store != reference.store_id || digest != reference.sha256 {
        return Err(invalid());
    }
    let evidence = BoundedRetirementEvidence::decode_verified(&payload, &digest, &store, mutation)
        .map_err(|_| invalid())?;
    if evidence.active_revision() != reference.active_revision {
        return Err(invalid());
    }
    Ok(evidence)
}

fn check(version: Version, proof: &GroupProof) -> Result<()> {
    if !matches!(version, Version::Indexed | Version::Collection)
        || !record::digest(&proof.key)
        || !record::digest(&proof.source_sha256)
        || !record::digest(&proof.observation_sha256)
        || !(1..=65_536).contains(&proof.records)
    {
        return Err(invalid());
    }
    Ok(())
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
