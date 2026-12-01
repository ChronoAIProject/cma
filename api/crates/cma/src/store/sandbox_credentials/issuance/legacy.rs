//! Promotion cannot turn a legacy, possibly dispatched mint into fresh work.
use super::*;
use crate::store::sandbox_mongo::MongoSandboxStore;
use layer2_core::sandbox::{
    SandboxImageRotationPhase, SandboxLifecycleOperation, SandboxRevivePhase, SandboxWorkStep,
};
use layer2_core::SandboxId;

pub(in crate::store) async fn preserve(
    store: &MongoSandboxStore,
    previous: &Sandbox,
    next: &Sandbox,
    session: &mut ClientSession,
) -> Result<(), mongodb::error::Error> {
    if previous.work.authority_protocol.is_some()
        || next.work.authority_protocol.is_none()
        || (previous.work.lease.is_none() && previous.work.attempts == 0)
        || !may_have_minted(previous)
    {
        return Ok(());
    }
    if previous.id != next.id || previous.owner != next.owner {
        return Err(mongodb::error::Error::custom(
            "legacy issuance promotion changed sandbox lineage",
        ));
    }
    let rows = store
        .client
        .database(&store.sandboxes.namespace().db)
        .collection::<Document>(COLLECTION);
    if let Some(row) = rows
        .find_one(doc! {"_id":previous.id.as_str()})
        .session(&mut *session)
        .await?
    {
        let retained = decode(row).map_err(mongodb::error::Error::custom)?;
        if retained.sandbox_id != previous.id || retained.owner != previous.owner {
            return Err(mongodb::error::Error::custom(
                "retained legacy issuance belongs to a different sandbox owner",
            ));
        }
        return Ok(());
    }
    let lease = next
        .work
        .lease
        .as_ref()
        .ok_or_else(|| mongodb::error::Error::custom("promoted mint claim is absent"))?;
    let intent = CredentialIssuance {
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
    };
    let marked = store
        .sandboxes
        .update_one(
            doc! {"_id":previous.id.as_str(),
            "credential_issuance_fence":{"$exists":false}},
            doc! {"$set":{"credential_issuance_fence":1_i64}},
        )
        .session(&mut *session)
        .await?;
    if marked.matched_count != 1 {
        return Err(mongodb::error::Error::custom(
            "legacy issuance marker is inconsistent",
        ));
    }
    rows.insert_one(document(&intent).map_err(mongodb::error::Error::custom)?)
        .session(session)
        .await?;
    tracing::debug!(
        sandbox_id = %intent.sandbox_id,
        claim_fence = intent.original_fence,
        "staged unresolved historical credential issuance evidence"
    );
    Ok(())
}

fn unobserved_evidence_id(sandbox: &SandboxId, claim_fence: u64) -> String {
    // Preserve the storage format for historical rows. This identifies local
    // evidence only. The historical issuer operation is unknown.
    let lineage = format!("cma:unobserved-issuance:{}:{claim_fence}", sandbox.as_str());
    let id = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, lineage.as_bytes());
    format!("mint_{}", id.simple())
}

fn may_have_minted(sandbox: &Sandbox) -> bool {
    sandbox.credential.source.is_managed()
        && match sandbox.work.step {
            SandboxWorkStep::MintInitialCredential | SandboxWorkStep::MintRotatedCredential => true,
            SandboxWorkStep::RunLifecycleOperation => {
                sandbox.needs_service_access_credential()
                    && matches!(
                        &sandbox.lifecycle.operation,
                        Some(
                            SandboxLifecycleOperation::Revive {
                                phase: SandboxRevivePhase::CredentialDelivery,
                                ..
                            } | SandboxLifecycleOperation::ImageRotation {
                                phase: SandboxImageRotationPhase::CredentialDelivery,
                                ..
                            }
                        )
                    )
            }
            _ => false,
        }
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
}
