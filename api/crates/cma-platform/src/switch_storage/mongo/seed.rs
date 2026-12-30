use crate::{
    runtime_switches::{
        BooleanDiff, ChangeId, ChangeReceipt, ReasonCode, StoredSwitches, SwitchFailure,
    },
    SubjectId,
};
use cma_runtime_policy::{RegistryV1, Revision, Scope, SnapshotVersion, SwitchValues};
use mongodb::{bson::DateTime, ClientSession};
use sha2::{Digest, Sha256};

use super::{abort, rows, unavailable, MongoRuntimeSwitchStore, RuntimeSwitchBackend};

pub struct SeedPlan {
    overrides: SwitchValues,
}

impl SeedPlan {
    pub fn dry_run(replicas: &[SwitchValues]) -> Result<Self, SwitchFailure> {
        let (first, rest) = replicas.split_first().ok_or(SwitchFailure::InvalidChange)?;
        first
            .require_complete(Scope::AgentManager)
            .map_err(|_| SwitchFailure::InvalidChange)?;
        if rest.iter().any(|values| values != first) {
            return Err(SwitchFailure::InvalidChange);
        }
        Ok(Self {
            overrides: first.clone(),
        })
    }

    pub fn values(&self) -> &SwitchValues {
        &self.overrides
    }

    /// Called only by the explicitly authorized initializer.
    pub async fn initialize<B: RuntimeSwitchBackend>(
        self,
        store: &MongoRuntimeSwitchStore<B>,
        id: ChangeId,
        actor: SubjectId,
    ) -> Result<ChangeReceipt, SwitchFailure> {
        use cma_kit_mongo::transactions::{commit_with, CommitResolution};
        use mongodb::options::{ReadConcern, WriteConcern};

        id.validate()?;
        let stored = StoredSwitches {
            version: SnapshotVersion::v1(id.epoch, Revision::ZERO.next().expect("first revision")),
            overrides: self.overrides,
        };
        let receipt = ChangeReceipt {
            id,
            version: stored.version.clone(),
            actor,
            committed_at_ms: DateTime::now().timestamp_millis(),
            reason_code: ReasonCode::Initialize,
            issue_number: None,
            diff: stored
                .overrides
                .iter()
                .map(|(key, value)| BooleanDiff {
                    key,
                    before_override: None,
                    after_override: Some(value),
                    before_effective: key.spec().default,
                    after_effective: value,
                })
                .collect(),
        };
        let input = serde_json::to_vec(&(
            RegistryV1::defaults_hash(),
            &stored.overrides,
            &receipt.actor,
        ))
        .map_err(|_| SwitchFailure::InvalidChange)?;
        let digest = format!("{:x}", Sha256::digest(input));
        if let Some(existing) = store.fetch_receipt(id).await? {
            return Ok(super::replay(existing, &digest)?.receipt);
        }
        let mut session = store
            .database
            .client()
            .start_session()
            .await
            .map_err(|error| unavailable("seed_session", &error))?;
        session
            .start_transaction()
            .read_concern(ReadConcern::snapshot())
            .write_concern(WriteConcern::majority())
            .await
            .map_err(|error| unavailable("seed_start", &error))?;
        if let Err(error) = insert(store, &mut session, &stored, &receipt, &digest).await {
            abort::<B>(&mut session).await;
            return match error {
                super::AttemptFailure::Driver(error)
                    if cma_kit_mongo::transactions::is_confirmed_body_retry(&error) =>
                {
                    match store.fetch_receipt(id).await? {
                        Some(existing) => Ok(super::replay(existing, &digest)?.receipt),
                        None => Err(SwitchFailure::VersionConflict),
                    }
                }
                super::AttemptFailure::Driver(error) => Err(unavailable("seed_write", &error)),
                super::AttemptFailure::Domain(error) => Err(error),
            };
        }
        match commit_with(&mut super::PolicyCommit::<B>(
            &mut session,
            std::marker::PhantomData,
        ))
        .await
        {
            CommitResolution::Committed => Ok(receipt),
            CommitResolution::Retry(error) => Err(unavailable("seed_commit_retry", &error)),
            CommitResolution::Unknown(_) | CommitResolution::Failed(_) => {
                Ok(store.resolve_commit(session, id, &digest).await?.receipt)
            }
        }
    }
}

async fn insert<B: RuntimeSwitchBackend>(
    store: &MongoRuntimeSwitchStore<B>,
    session: &mut ClientSession,
    stored: &StoredSwitches,
    receipt: &ChangeReceipt,
    digest: &str,
) -> Result<(), super::AttemptFailure> {
    store
        .settings
        .insert_one(rows::policy_document(stored, receipt)?)
        .session(&mut *session)
        .await?;
    store
        .changes
        .insert_one(rows::receipt_document(receipt, digest)?)
        .session(session)
        .await?;
    Ok(())
}
