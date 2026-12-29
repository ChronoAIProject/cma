use super::*;
use crate::document_artifacts::digest;
use crate::mongo_store::mongo;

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
        if !quota::generation_enabled(&state)? {
            return Err(DocumentError::Unavailable.into());
        }
        Ok(Binding::read(&state, &self.namespace)?)
    }

    // formal: blocked — MongoDB Collection::find_one supplies either live content or retained audit. BSON decoding and the terminal obligation lookup bind that row to the requested source.
    pub(super) async fn document(
        &self,
        source: &DocumentSourceReservation,
        session: &mut ClientSession,
    ) -> Result<Option<crate::document_artifacts::StoredDocument>, quota::QuotaError> {
        let Some(row) = self
            .documents
            .rows
            .find_one(doc! { "_id": &source.document_id })
            .session(&mut *session)
            .await?
        else {
            return Ok(None);
        };
        if let Some((tombstone, _)) = crate::mongo_store::deletion::decode_audit(&row)? {
            if tombstone.owner_hash != source.owner_hash
                || !reclamation_slots::terminal(&self.ledger, source, session).await?
            {
                return Err(DocumentError::Corrupt.into());
            }
            return Ok(None);
        }
        let record = mongo::decode(&row)?;
        if digest(record.metadata.owner_subject.as_bytes()) != source.owner_hash {
            return Err(DocumentError::Corrupt.into());
        }
        Ok(Some(record))
    }
    // formal: blocked — MongoDB replace_one, update_one and delete_one implement exact authority settlement and charge debit in one ClientSession. settlement_binding, source_identity and owner_fenced check the installed binding, original source and owner fence. settlement_debit supplies the counter deltas, and document_debit checks the optional document-row deletion count.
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
        let owner = quota::owner_id(&source.owner_hash);
        let fenced = self
            .ledger
            .update_one(
                doc! { "_id": &owner, "kind": "owner" },
                doc! { "$inc": { "fence": 1_i64 } },
            )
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
        let [docs, bytes, objects] =
            crate::rules::settlement_debit(source, removed, active, other, release)?;
        let deleted_document = if docs == 1 {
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
        crate::rules::document_debit(docs, deleted_document)?;
        let updated = self
            .ledger
            .update_one(
                doc! { "_id": owner, "documents": { "$gte": docs }, "bytes": { "$gte": bytes },
                "objects": { "$gte": objects } },
                doc! { "$inc": { "documents": -docs, "bytes": -bytes, "objects": -objects } },
            )
            .session(session)
            .await?;
        crate::rules::owner_fenced(updated.matched_count)?;
        Ok(())
    }
}
