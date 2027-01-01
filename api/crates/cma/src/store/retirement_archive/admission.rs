//! Admit an archive for a test. No command of the application admits one.
use super::*;
use crate::store::{
    account_erasure::sandbox_claims::without_claim,
    channel_storage_retention, sandbox_events,
    sandbox_mongo::{record_bson, signed, start_transaction},
    transaction_terminal::GuardedTerminal as _,
};
use layer2_core::sandbox::retirement_archive::RetirementArchiveRequirement;

impl ArchiveStore {
    pub(crate) async fn admit(&self, request: &Request, bytes: &[u8]) -> Result<()> {
        request.validate()?;
        let mut session = self.client.start_session().await.map_err(|_| REFUSED)?;
        start_transaction(&mut session).await.map_err(|_| REFUSED)?;
        let result = self.admit_in(&mut session, request, bytes).await;
        if result.is_err() {
            let _ = session.abort_guarded().await;
            return result;
        }
        self.release().commit(session, request, bytes, None).await
    }
    async fn admit_in(
        &self,
        session: &mut ClientSession,
        request: &Request,
        bytes: &[u8],
    ) -> Result<()> {
        let current = self
            .parents()
            .find_one(without_claim(doc! {"_id": &request.sandbox_id}))
            .session(&mut *session)
            .await
            .map_err(|_| REFUSED)?
            .ok_or(REFUSED)?;
        let mut parent = read_sandbox(&current).map_err(|_| REFUSED)?;
        if parent.lifecycle.retirement_archive.is_some() {
            accepted(&current, request, bytes)?;
            return Ok(());
        }
        let source = mongodb::bson::serialize_to_vec(&current).map_err(|_| REFUSED)?;
        let now = layer2_core::now_rfc3339();
        if source.len() > 1024 * 1024
            || digest(&source) != request.source_sha256
            || parent.revision != request.expected_revision
            || parent.status != SandboxStatus::Retiring
            || parent
                .work
                .lease
                .as_ref()
                .is_some_and(|l| l.expires_at > now)
            || parent
                .lifecycle
                .home
                .as_ref()
                .and_then(|h| h.attachment())
                .and_then(|h| h.identity().ok())
                .as_deref()
                != Some(&request.home_identity)
            || channel_storage_retention::has_marker(&current)
        {
            return Err(REFUSED);
        }
        if channel_storage_retention::required(
            &self.database,
            &request.sandbox_id,
            Some(&current),
            Some(&mut *session),
        )
        .await
        .map_err(|_| REFUSED)?
        {
            return Err(REFUSED);
        }
        // The retained intent must be an actual event of this original parent,
        // independently selected by the release owner, never a new delete call.
        let intent=self.database.collection::<Document>("sandbox_events")
            .find_one(doc!{"sandbox_id":&request.sandbox_id,"record.kind.type":"status_changed","record.kind.to":"retiring"})
            .sort(doc!{"seq":-1}).session(&mut *session).await.map_err(|_|REFUSED)?.ok_or(REFUSED)?;
        let event = sandbox_events::read_event(&intent).map_err(|_| REFUSED)?;
        if event.sandbox_id.as_str() != request.sandbox_id {
            return Err(REFUSED);
        }
        if digest(&mongodb::bson::serialize_to_vec(&intent).map_err(|_| REFUSED)?)
            != request.retirement_intent_sha256
        {
            return Err(REFUSED);
        }
        parent.lifecycle.retirement_archive = Some(RetirementArchiveRequirement {
            format: 1,
            operation_id: request.operation_id.clone(),
            plan_sha256: digest(bytes),
            source_sha256: request.source_sha256.clone(),
            exclusion_sha256: request.exclusion_sha256.clone(),
            verified: None,
        });
        let original = doc! {"request":binary(bytes),"source":binary(&source),"intent":binary(&mongodb::bson::serialize_to_vec(&intent).map_err(|_|REFUSED)?)};
        self.release()
            .advance(session, &current, parent, Some(original))
            .await
    }
    pub(crate) async fn retain_manifest(
        &self,
        request: &Request,
        bytes: &[u8],
        receipt: &ObjectReceipt,
    ) -> Result<()> {
        self.put_reference(request, bytes, MANIFEST, receipt).await
    }
    pub(crate) async fn retain_restore(
        &self,
        request: &Request,
        bytes: &[u8],
        receipt: &ObjectReceipt,
    ) -> Result<()> {
        self.put_reference(request, bytes, RESTORE, receipt).await
    }
    async fn put_reference(
        &self,
        request: &Request,
        bytes: &[u8],
        field: &str,
        receipt: &ObjectReceipt,
    ) -> Result<()> {
        let current = self.inspect(&request.sandbox_id).await?;
        let parent = accepted(&current, request, bytes)?;
        if parent
            .lifecycle
            .retirement_archive
            .as_ref()
            .ok_or(REFUSED)?
            .verified
            .is_some()
        {
            return Err(REFUSED);
        }
        let value = record_bson(receipt).map_err(|_| REFUSED)?;
        if let Some(existing) = current.get(field) {
            return if existing == &value {
                Ok(())
            } else {
                Err(REFUSED)
            };
        }
        let mut filter = doc! {"_id":&request.sandbox_id,"revision":signed(parent.revision,"archive revision").map_err(|_|REFUSED)?};
        filter.insert(field, doc! {"$exists":false});
        let mut fields = Document::new();
        fields.insert(field, value.clone());
        let outcome = self
            .parents()
            .update_one(filter, doc! {"$set":fields})
            .await;
        if outcome.is_ok_and(|r| r.matched_count == 1) {
            return Ok(());
        }
        let current = self.inspect(&request.sandbox_id).await?;
        accepted(&current, request, bytes)?;
        if current.get(field) == Some(&value) {
            Ok(())
        } else {
            Err(REFUSED)
        }
    }
}
