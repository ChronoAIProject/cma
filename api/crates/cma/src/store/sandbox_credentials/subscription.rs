//! Check the owner's credential inventory in a single read-only snapshot.
use super::*;
use layer2_core::sandbox::SandboxCredentialState;
use mongodb::{
    options::{Hint, ReadConcern},
    ClientSession,
};
use std::collections::HashSet;

const PAGE: usize = 128;

#[async_trait::async_trait]
impl layer1_public::rest::SubscriptionKeyStore for MongoSandboxCredentialStore {
    async fn outside_sandboxes(&self, owner: &SubjectId, id: &str, hash: &str) -> bool {
        matches!(
            tokio::time::timeout(
                std::time::Duration::from_secs(2),
                self.external_key(owner, id, hash)
            )
            .await,
            Ok(Ok(true))
        )
    }
}

impl MongoSandboxCredentialStore {
    async fn external_key(
        &self,
        owner: &SubjectId,
        key: &str,
        hash: &str,
    ) -> mongodb::error::Result<bool> {
        let mut session = self.client.start_session().snapshot(true).await?;
        // The owner index includes retired Sandboxes. Purge retains the parent
        // while material, revocation or outstanding issuance obligations exist.
        let mut rows = self
            .sandboxes
            .find(doc! {"owner":owner.as_str()})
            .hint(Hint::Name("sandboxes_owner_page".into()))
            .projection(doc! {"record.owner":1,"record.credential":1,"credential_issuance_fence":1})
            .batch_size(PAGE as u32)
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await?;
        let mut ids = Vec::with_capacity(PAGE);
        let mut fenced = HashSet::new();
        while let Some(row) = rows.next(&mut session).await.transpose()? {
            let (Ok(id), Ok(record)) = (row.get_str("_id"), row.get_document("record")) else {
                return Ok(false);
            };
            if record.get_str("owner").ok() != Some(owner.as_str()) {
                return Ok(false);
            }
            let Some(credential) = record.get("credential").cloned().and_then(|value| {
                mongodb::bson::deserialize_from_bson::<SandboxCredentialState>(value).ok()
            }) else {
                return Ok(false);
            };
            if !credential.validate()
                || !approval::credential_allows(&credential, key, Some(hash), false)
            {
                return Ok(false);
            }
            if row.contains_key("credential_issuance_fence")
                && row.get_i64("credential_issuance_fence").ok() != Some(0)
            {
                fenced.insert(id.to_owned());
            }
            ids.push(id.to_owned());
            if ids.len() == PAGE {
                if !self
                    .external_in_page(&mut session, owner, &ids, &mut fenced, key, hash)
                    .await?
                {
                    return Ok(false);
                }
                ids.clear();
            }
        }
        if ids.is_empty() {
            return Ok(true);
        }
        self.external_in_page(&mut session, owner, &ids, &mut fenced, key, hash)
            .await
    }

    async fn external_in_page(
        &self,
        session: &mut ClientSession,
        owner: &SubjectId,
        ids: &[String],
        fenced: &mut HashSet<String>,
        key: &str,
        hash: &str,
    ) -> mongodb::error::Result<bool> {
        let mut intents = self
            .intents
            .find(doc! {"_id":{"$in":ids}})
            .read_concern(ReadConcern::snapshot())
            .session(&mut *session)
            .await?;
        while let Some(row) = intents.next(&mut *session).await.transpose()? {
            let Ok(intent) = decode_issuance_record(row) else {
                return Ok(false);
            };
            if &intent.owner != owner || intent.state != crate::sandbox::IssuanceState::Accepted {
                return Ok(false);
            }
            fenced.remove(intent.sandbox_id.as_str());
        }
        if !fenced.is_empty() {
            return Ok(false);
        }
        // Match both provider IDs and the local IDs used for supplied keys.
        let query = doc! {"sandbox_id":{"$in":ids},"provider_key_id":{"$in":[key,format!("provided-{hash}")]}};
        for collection in [
            self.collection.clone_with_type::<Document>(),
            self.revocations.clone_with_type::<Document>(),
        ] {
            if collection
                .find_one(query.clone())
                .projection(doc! {"_id":1})
                .read_concern(ReadConcern::snapshot())
                .session(&mut *session)
                .await?
                .is_some()
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
#[path = "subscription_tests.rs"]
mod tests;
