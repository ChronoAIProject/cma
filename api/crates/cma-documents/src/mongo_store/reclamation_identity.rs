use super::*;
use crate::document_artifacts::digest;
use crate::mongo_store::mongo;
use crate::rules::{
    mongo_quota::settlement_owner, reclaim_document_plan, require_reclaim_terminal, ReclaimDocument, ReclaimDocumentPlan,
};

impl ReclamationStore {
    // formal: blocked — MongoDB Collection::find_one in the transaction supplies current generation and namespace evidence.
    pub(super) async fn binding(
        &self,
        session: &mut ClientSession,
    ) -> Result<Binding, quota::QuotaError> {
        let state = self
            .ledger
            .find_one(doc! {"_id":quota::STATE})
            .session(session)
            .await?
            .ok_or(DocumentError::Unavailable)?;
        crate::rules::require_generations(quota::generation_enabled(&state)?)?;
        Ok(Binding::read(&state, &self.namespace)?)
    }

    // formal: blocked — MongoDB Collection::find_one supplies either live content or retained audit. BSON decoding and SHA-256 supply the row kind and observed owner. reclaim_document_plan preserves a matching live row and looks up a terminal obligation only for a matching audit.
    pub(super) async fn document(
        &self,
        source: &DocumentSourceReservation,
        session: &mut ClientSession,
    ) -> Result<Option<crate::document_artifacts::StoredDocument>, quota::QuotaError> {
        let row = self
            .documents
            .rows
            .find_one(doc! { "_id": &source.document_id })
            .session(&mut *session)
            .await?;
        let observed = match row {
            None => ReclaimDocument::Absent,
            Some(row) => {
                if let Some((tombstone, _)) = crate::mongo_store::deletion::decode_audit(&row)? {
                    ReclaimDocument::Audit {
                        owner_hash: tombstone.owner_hash,
                    }
                } else {
                    let record = mongo::decode(&row)?;
                    let owner_hash = digest(record.metadata.owner_subject.as_bytes());
                    ReclaimDocument::Live {
                        row: record,
                        owner_hash,
                    }
                }
            }
        };
        match reclaim_document_plan(source, observed)? {
            ReclaimDocumentPlan::Return(document) => Ok(document),
            ReclaimDocumentPlan::ReadTerminal => {
                let terminal = reclamation_slots::terminal(&self.ledger, source, session).await?;
                require_reclaim_terminal(terminal)?;
                Ok(None)
            }
        }
    }
    // formal: blocked — MongoDB replace_one, update_one and delete_one implement exact authority settlement and charge debit in one ClientSession. settlement_binding, source_identity and owner_fenced check the installed binding, original source and owner fence. settlement_owner selects slot deletion and the exact owner counter bounds and deltas, and document_debit checks the optional deletion count.
    pub(super) async fn settle_transaction(
        &self,
        claim: &DeleteClaim,
        session: &mut ClientSession,
    ) -> Result<(), quota::QuotaError> {
        let installed = self.binding(session).await?;
        crate::rules::settlement_binding(
            installed.settlement_evidence(),
            claim.binding.settlement_evidence(),
        )?;
        let source = &claim.source;
        let row = self
            .ledger
            .find_one(doc! { "_id": object_authority::key(source) })
            .session(&mut *session)
            .await?
            .ok_or(DocumentError::Corrupt)?;
        let mut authority = Authority::decode(&row)?;
        if !crate::rules::source_identity(&authority.source, source) {
            return Err(DocumentError::Corrupt.into());
        }
        let expected = authority.condition();
        authority.settle(claim.generation, &claim.holder)?;
        self.replace(expected, &authority, session).await?;

        // Owner admissions increment this same row before testing slot usage.
        // It serializes the last-object decision with admission for another digest.
        let (selector, increment) = super::super::write_plan::owner_update(
            crate::rules::mongo_write::owner_fence(
                &source.owner_hash, crate::rules::mongo_write::OwnerFenceGuard::Settlement,
            ),
        );
        let fenced = self
            .ledger
            .update_one(selector, increment)
            .session(&mut *session)
            .await?;
        crate::rules::owner_fenced(fenced.matched_count)?;
        let charge = quota::object_row(source)?;
        let removed = self
            .ledger
            .delete_one(charge)
            .session(&mut *session)
            .await?
            .deleted_count;
        crate::rules::owner_fenced(removed)?;
        let active = self.document(source, session).await?.is_some();
        let other = !active
            && self
                .ledger
                .find_one(quota::object_range(source))
                .projection(doc! { "_id": 1 })
                .session(&mut *session)
                .await?
                .is_some();
        let release = !active
            && !other
            && reclamation_slots::can_release(&self.ledger, source, session).await?;
        let plan = settlement_owner(source, removed, active, other, release)?;
        let deleted_document = if plan.delete_document {
            Some(
                self.ledger
                    .delete_one(quota::document_row(source))
                    .session(&mut *session)
                    .await?
                    .deleted_count,
            )
        } else {
            None
        };
        crate::rules::document_debit(plan.documents, deleted_document)?;
        let [documents, bytes, objects] = plan.changes;
        let updated = self
            .ledger
            .update_one(
                doc! { "_id": quota::owner_id(plan.owner), "documents": { (plan.sufficient_operator): plan.documents },
                "bytes": { (plan.sufficient_operator): plan.bytes }, "objects": { (plan.sufficient_operator): plan.objects } },
                doc! { "$inc": { "documents": documents, "bytes": bytes, "objects": objects } },
            )
            .session(session)
            .await?;
        crate::rules::owner_fenced(updated.matched_count)?;
        Ok(())
    }
}
