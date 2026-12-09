//! First durable lane publication, fenced by the controller cutover epoch.
use mongodb::bson::Document;

use super::*;
use crate::store::transaction_terminal::GuardedTerminal as _;

impl MongoReleasedRuntimes {
    fn cutover_authority(&self, epoch: uuid::Uuid, writer: &BootWriter) -> Document {
        // The rollout controller writes this authorization only after excluding
        // predecessor writers. The application never creates or enables it.
        doc! {
            "_id": format!("runtime_pointer_cutover:{}", self.deployment),
            "deployment": &self.deployment,
            "document_schema_version": crate::store::schema::DOCUMENT_SCHEMA_VERSION,
            "epoch": epoch.to_string(),
            "build_digest": &writer.build_digest,
            "state": "fenced",
        }
    }

    fn settings(&self) -> Collection<Document> {
        majority_collection(&self.database, crate::store::settings::SETTINGS)
    }

    /// The rollout controller authorized this build to publish the first lane.
    pub(crate) async fn verify_cutover(
        &self,
        epoch: uuid::Uuid,
        writer: &BootWriter,
    ) -> Result<(), SandboxStoreError> {
        self.settings()
            .find_one(self.cutover_authority(epoch, writer))
            .await
            .map_err(unavailable)?
            .map(|_| ())
            .ok_or_else(|| SandboxStoreError::Unavailable("runtime pointer cutover".into()))
    }

    /// Publish `record` as the lane's first release. Withdrawal and publication
    /// contend on the same authorization, so a closed approval cannot be used.
    pub(crate) async fn publish_bootstrap(
        &self,
        writer: &BootWriter,
        record: &ReleasedLaneRecord,
        epoch: uuid::Uuid,
    ) -> Result<(), SandboxStoreError> {
        let mut session = self.session().await?;
        if let Err(error) = self
            .publish_bootstrap_in(writer, record, epoch, &mut session)
            .await
        {
            if let Err(abort) = session.abort_guarded().await {
                tracing::warn!(%abort, "runtime pointer publication abort was not acknowledged");
            }
            return Err(error);
        }
        match session.commit_guarded().await {
            Ok(()) => Ok(()),
            Err(error) if error.contains_label("UnknownTransactionCommitResult") => {
                tracing::warn!(%error, "runtime pointer publication outcome is uncertain; checking durable lane");
                match self.load(record.lane).await? {
                    Some(current) if current == *record => Ok(()),
                    Some(_) => Err(SandboxStoreError::Conflict),
                    None => Err(unavailable(error)),
                }
            }
            Err(error) => Err(unavailable(error)),
        }
    }

    async fn publish_bootstrap_in(
        &self,
        writer: &BootWriter,
        record: &ReleasedLaneRecord,
        epoch: uuid::Uuid,
        session: &mut ClientSession,
    ) -> Result<(), SandboxStoreError> {
        let fenced = self
            .settings()
            .update_one(
                self.cutover_authority(epoch, writer),
                doc! {"$inc":{"decision_fence":1_i64}},
            )
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        if fenced.matched_count != 1 {
            return Err(SandboxStoreError::Unavailable(
                "runtime pointer cutover".into(),
            ));
        }
        self.protect_boot_effect_in(writer, Some(&mut *session))
            .await?;
        self.insert_bootstrap(record, Some(session)).await
    }
}
