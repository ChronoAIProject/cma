//! Read committed erasure fences while validating new catalogue pins.
use cma_kit_mongo::majority_collection;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Database,
};

use crate::rules::{bot_profile_pins, profile_pin_digest_matches, BotProfilePin};

use super::{
    AgentProfileRevision, ProfileStoreError, SandboxProfileRevision, WorkspaceProfileRevision,
};

/// The active schema's original revision decoders.
#[derive(Clone, Copy)]
pub struct ProfilePinDecoders {
    pub agent: fn(&Document) -> Result<AgentProfileRevision, ProfileStoreError>,
    pub workspace: fn(&Document) -> Result<WorkspaceProfileRevision, ProfileStoreError>,
    pub sandbox: fn(&Document) -> Result<SandboxProfileRevision, ProfileStoreError>,
}

pub struct ProfilePinAdmission<'a> {
    pub database: &'a Database,
    pub document_schema_version: i64,
    pub decoders: ProfilePinDecoders,
}

impl ProfilePinAdmission<'_> {
    /// Validate the supplied Sandbox, Workspace and Agent pins in their caller order.
    // formal: blocked — The MongoDB driver supplies each revision and fence receipt. | rules::bot_profile_pins, rules::profile_pin_digest_matches
    pub async fn bot_profiles(
        &self,
        sandbox: (&str, u32, &str),
        workspace: (&str, u32, &str),
        agent: (&str, u32, &str),
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        for pin in bot_profile_pins(sandbox, workspace, agent) {
            let available = match pin {
                BotProfilePin::Sandbox((id, revision, digest)) => {
                    self.sandbox(id, revision, Some(digest), session).await?
                }
                BotProfilePin::Workspace((id, revision, digest)) => {
                    self.workspace(id, revision, Some(digest), session).await?
                }
                BotProfilePin::Agent((id, revision, digest)) => {
                    self.agent(id, revision, Some(digest), session).await?
                }
            };
            if !available {
                return Ok(false);
            }
        }
        Ok(true)
    }

    // formal: blocked — MongoDB session reads supply the exact revision and fence evidence. | rules::profile_pin_digest_matches
    pub async fn sandbox(
        &self,
        id: &str,
        revision: u32,
        digest: Option<&str>,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        let Some(row) = self
            .exact("sandbox_profile_revisions", id, revision, session)
            .await?
        else {
            return Ok(false);
        };
        let Ok(pin) = (self.decoders.sandbox)(&row) else {
            return Ok(false);
        };
        if !profile_pin_digest_matches(digest, &pin.digest)
            || !self.unfenced("sandbox_profiles", id, session).await?
        {
            return Ok(false);
        }
        // Profiles have a fixed three-level graph; content validation bounds each
        // child list. Every inherited exact pin shares the admission transaction.
        for reference in &pin.content.workspace_profiles {
            if !self
                .workspace(reference.id.as_str(), reference.revision, None, session)
                .await?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    // formal: blocked — MongoDB session reads supply the exact revision and fence evidence. | rules::profile_pin_digest_matches
    pub async fn workspace(
        &self,
        id: &str,
        revision: u32,
        digest: Option<&str>,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        let Some(row) = self
            .exact("workspace_profile_revisions", id, revision, session)
            .await?
        else {
            return Ok(false);
        };
        let Ok(pin) = (self.decoders.workspace)(&row) else {
            return Ok(false);
        };
        if !profile_pin_digest_matches(digest, &pin.digest)
            || !self.unfenced("workspace_profiles", id, session).await?
        {
            return Ok(false);
        }
        for reference in &pin.content.agent_profiles {
            if !self
                .agent(reference.id.as_str(), reference.revision, None, session)
                .await?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    // formal: blocked — MongoDB session reads supply the exact revision and fence evidence. | rules::profile_pin_digest_matches
    pub async fn agent(
        &self,
        id: &str,
        revision: u32,
        digest: Option<&str>,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        let Some(row) = self
            .exact("agent_profile_revisions", id, revision, session)
            .await?
        else {
            return Ok(false);
        };
        let Ok(pin) = (self.decoders.agent)(&row) else {
            return Ok(false);
        };
        if !profile_pin_digest_matches(digest, &pin.digest) {
            return Ok(false);
        }
        self.unfenced("agent_profiles", id, session).await
    }

    // formal: no decision — Read the supplied revision coordinates in the active schema.
    pub async fn exact(
        &self,
        collection: &str,
        id: &str,
        revision: u32,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<Option<Document>> {
        majority_collection::<Document>(self.database, collection)
            .find_one(doc! {
                "profile_id":id, "revision":i64::from(revision),
                "document_schema_version":self.document_schema_version,
            })
            .session(session)
            .await
    }

    // formal: no decision — Project existence from the MongoDB fence query.
    async fn unfenced(
        &self,
        collection: &str,
        id: &str,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        let row = majority_collection::<Document>(self.database, collection)
            .find_one(doc! {
                "_id":id, "document_schema_version":self.document_schema_version,
                "account_erasure_fenced":{"$ne":true},
            })
            .projection(doc! {"_id":1})
            .session(session)
            .await?;
        Ok(row.is_some())
    }
}
