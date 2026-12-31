//! Promotion cannot turn a legacy, possibly dispatched mint into fresh work.

use layer2_core::{sandbox::Sandbox, SandboxId};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::record::{checked_document, decode};
use super::rules::{
    legacy_issuance_marked, legacy_issuance_may_have_minted, legacy_issuance_promoted,
    legacy_issuance_same_lineage, LegacyIssuancePromotion,
};
use super::{CredentialIssuance, IssuanceIdentity, IssuanceState};
use crate::CoreStore;

impl CoreStore {
    /// Keep an unresolved issuance for old work that may have sent a mint.
    // formal: core — Keep old work that may have sent a mint, once and only for its own Sandbox and owner. | credential_issuance::rules::legacy_issuance_promoted
    pub async fn preserve_legacy_issuance(
        &self,
        previous: &Sandbox,
        next: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<(), mongodb::error::Error> {
        if !legacy_issuance_promoted(LegacyIssuancePromotion {
            had_protocol: previous.work.authority_protocol.is_some(),
            has_protocol: next.work.authority_protocol.is_some(),
            leased: previous.work.lease.is_some(),
            attempts: previous.work.attempts,
            managed: previous.credential.source.is_managed(),
        }) {
            return Ok(());
        }
        if !legacy_issuance_same_lineage(
            previous.id.as_str(),
            previous.owner.as_str(),
            next.id.as_str(),
            next.owner.as_str(),
        ) {
            return Err(mongodb::error::Error::custom(
                "legacy issuance promotion changed sandbox lineage",
            ));
        }
        let sandboxes = self.sandboxes();
        let row = sandboxes
            .find_one(doc! {"_id": previous.id.as_str()})
            .projection(doc! {"record.work.step": 1, "record.lifecycle.operation": 1})
            .session(&mut *session)
            .await?
            .ok_or_else(|| mongodb::error::Error::custom("historical mint Sandbox is absent"))?;
        if !may_have_minted(&row, previous.needs_service_access_credential())? {
            return Ok(());
        }
        let rows = self.credential_issuance_documents();
        if let Some(row) = rows
            .find_one(doc! {"_id":previous.id.as_str()})
            .session(&mut *session)
            .await?
        {
            let retained = decode(row).map_err(mongodb::error::Error::custom)?;
            if !legacy_issuance_same_lineage(
                retained.sandbox_id.as_str(),
                retained.owner.as_str(),
                previous.id.as_str(),
                previous.owner.as_str(),
            ) {
                return Err(mongodb::error::Error::custom(
                    "retained legacy issuance belongs to a different sandbox owner",
                ));
            }
            return Ok(());
        }
        let intent = unobserved_issuance(next)?;
        let marked = sandboxes
            .update_one(
                doc! {"_id":previous.id.as_str(),
                "credential_issuance_fence":{"$exists":false}},
                doc! {"$set":{"credential_issuance_fence":1_i64}},
            )
            .session(&mut *session)
            .await?;
        if !legacy_issuance_marked(marked.matched_count) {
            return Err(mongodb::error::Error::custom(
                "legacy issuance marker is inconsistent",
            ));
        }
        rows.insert_one(checked_document(&intent).map_err(mongodb::error::Error::custom)?)
            .session(session)
            .await?;
        tracing::debug!(
            sandbox_id = %intent.sandbox_id,
            claim_fence = intent.original_fence,
            "staged unresolved historical credential issuance evidence"
        );
        Ok(())
    }
}

/// Describe the mint that the promoted claim may have inherited.
// formal: blocked — Build the unresolved issuance of the promoted claim and refuse one without a claim or a next generation. | Layer 2 Sandbox | The verifier does not see the Sandbox; the test promotes one with and without a claim. | credential_issuance::a_promoted_claim_keeps_one_unresolved_issuance
pub fn unobserved_issuance(next: &Sandbox) -> Result<CredentialIssuance, mongodb::error::Error> {
    let lease = next
        .work
        .lease
        .as_ref()
        .ok_or_else(|| mongodb::error::Error::custom("promoted mint claim is absent"))?;
    Ok(CredentialIssuance {
        operation_id: unobserved_evidence_id(&next.id, lease.fence),
        sandbox_id: next.id.clone(),
        owner: next.owner.clone(),
        generation: next.credential.next_generation().ok_or_else(|| {
            mongodb::error::Error::custom("legacy credential generation overflow")
        })?,
        identity: IssuanceIdentity::LegacyUnobserved,
        owner_authority: None,
        original_holder: lease.holder.clone(),
        original_fence: lease.fence,
        created_at: next.updated_at.clone(),
        next_check_at: next.updated_at.clone(),
        state: IssuanceState::Unknown,
    })
}

// formal: no decision — Derive the stored evidence ID from the Sandbox and its claim.
fn unobserved_evidence_id(sandbox: &SandboxId, claim_fence: u64) -> String {
    // Preserve the storage format for historical rows. This identifies local
    // evidence only. The historical issuer operation is unknown.
    let lineage = format!("cma:unobserved-issuance:{}:{claim_fence}", sandbox.as_str());
    let id = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, lineage.as_bytes());
    format!("mint_{}", id.simple())
}

// formal: core — Read the step and the operation of the stored work and refuse a record without a step. | credential_issuance::rules::legacy_issuance_may_have_minted
fn may_have_minted(row: &Document, needs_credential: bool) -> Result<bool, mongodb::error::Error> {
    // The historical tags are local to the persistence adapter. No admitted
    // operation ID can be reconstructed from this evidence.
    let record = row
        .get_document("record")
        .map_err(mongodb::error::Error::custom)?;
    let step = record
        .get_document("work")
        .and_then(|work| work.get_document("step"))
        .map_err(mongodb::error::Error::custom)?;
    let operation = record
        .get_document("lifecycle")
        .and_then(|lifecycle| lifecycle.get_document("operation"))
        .ok();
    Ok(historical_mint_attempt(step, operation, needs_credential))
}

// formal: core — Pass the text tags of the step and the operation to the selection. | credential_issuance::rules::legacy_issuance_may_have_minted
fn historical_mint_attempt(
    step: &Document,
    operation: Option<&Document>,
    needs_credential: bool,
) -> bool {
    let tag = |name| operation.and_then(|operation| operation.get_str(name).ok());
    legacy_issuance_may_have_minted(
        step.get_str("kind").ok(),
        tag("purpose"),
        tag("phase"),
        needs_credential,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn historical_evidence_id_is_stable_and_scoped_to_the_claim() {
        let sandbox = SandboxId("sbx_fixture".into());
        let id = unobserved_evidence_id(&sandbox, 1);
        assert_eq!(id, unobserved_evidence_id(&sandbox, 1));
        assert_ne!(id, unobserved_evidence_id(&sandbox, 2));
        assert_ne!(
            id,
            unobserved_evidence_id(&SandboxId("sbx_other".into()), 1)
        );
        assert!(uuid::Uuid::parse_str(id.strip_prefix("mint_").unwrap()).is_ok());
    }

    #[test]
    fn historical_bson_preserves_possible_mint_dispatch() {
        for kind in ["mint_initial_credential", "mint_rotated_credential"] {
            assert!(historical_mint_attempt(&doc! {"kind": kind}, None, false));
        }
        let work = doc! {"kind": "run_lifecycle_operation"};
        for purpose in ["revive", "image_rotation"] {
            let operation = doc! {"purpose": purpose, "phase": "credential_delivery"};
            assert!(historical_mint_attempt(&work, Some(&operation), true));
            assert!(!historical_mint_attempt(&work, Some(&operation), false));
        }
        assert!(!historical_mint_attempt(
            &work,
            Some(&doc! {"purpose": "revive", "phase": "publish_active"}),
            true,
        ));
    }
}
