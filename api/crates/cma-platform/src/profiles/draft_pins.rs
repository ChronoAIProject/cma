//! Optional draft pins preserve unresolved-reference compatibility.
use cma_kit_mongo::majority_collection;
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};
use std::collections::BTreeSet;

use crate::{
    platform::PlatformDefaults,
    rules::{draft_pin_read, DraftPinRead},
};

use super::{
    index_plan::{
        AGENT_PROFILES, AGENT_PROFILE_REVISIONS, SANDBOX_PROFILES, SANDBOX_PROFILE_REVISIONS,
        WORKSPACE_PROFILES, WORKSPACE_PROFILE_REVISIONS,
    },
    pin_admission::ProfilePinAdmission,
    AgentProfileRef, SandboxProfile, SandboxProfileRef, WorkspaceProfile, WorkspaceProfileRef,
};

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pin {
    kind: Kind,
    id: String,
    revision: u32,
}
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Agent,
    Workspace,
    Sandbox,
}

impl Pin {
    // formal: no decision — Store the supplied ID and revision for this kind.
    pub fn agent(id: &str, revision: u32) -> Self {
        Self {
            kind: Kind::Agent,
            id: id.into(),
            revision,
        }
    }
    // formal: no decision — Store the supplied ID and revision for this kind.
    pub fn workspace(id: &str, revision: u32) -> Self {
        Self {
            kind: Kind::Workspace,
            id: id.into(),
            revision,
        }
    }
    // formal: no decision — Store the supplied ID and revision for this kind.
    pub fn sandbox(id: &str, revision: u32) -> Self {
        Self {
            kind: Kind::Sandbox,
            id: id.into(),
            revision,
        }
    }
    // formal: no decision — Project the kind to its fixed aggregate collection.
    fn aggregate(&self) -> &'static str {
        match self.kind {
            Kind::Agent => AGENT_PROFILES,
            Kind::Workspace => WORKSPACE_PROFILES,
            Kind::Sandbox => SANDBOX_PROFILES,
        }
    }
    // formal: no decision — Project the kind to its fixed revision collection.
    fn revisions(&self) -> &'static str {
        match self.kind {
            Kind::Agent => AGENT_PROFILE_REVISIONS,
            Kind::Workspace => WORKSPACE_PROFILE_REVISIONS,
            Kind::Sandbox => SANDBOX_PROFILE_REVISIONS,
        }
    }
    // formal: no decision — Dispatch the exact pin to its kind's existing reader.
    async fn available(
        &self,
        reader: &ProfilePinAdmission<'_>,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        match self.kind {
            Kind::Agent => reader.agent(&self.id, self.revision, None, session).await,
            Kind::Workspace => {
                reader
                    .workspace(&self.id, self.revision, None, session)
                    .await
            }
            Kind::Sandbox => reader.sandbox(&self.id, self.revision, None, session).await,
        }
    }
}

#[derive(Default)]
pub struct Pins {
    references: BTreeSet<Pin>,
    required: BTreeSet<Pin>,
    guards: Vec<(&'static str, Document)>,
}

impl Pins {
    // formal: no decision — Construct pins from the Workspace draft Agent reference fields.
    pub fn workspace(profile: &WorkspaceProfile) -> Self {
        Self {
            references: profile
                .draft
                .agent_profiles
                .iter()
                .map(|pin| Pin::agent(pin.id.as_str(), pin.revision))
                .collect(),
            ..Self::default()
        }
    }
    // formal: no decision — Construct pins from the Sandbox draft Workspace reference fields.
    pub fn sandbox(profile: &SandboxProfile) -> Self {
        Self {
            references: profile
                .draft
                .workspace_profiles
                .iter()
                .map(|pin| Pin::workspace(pin.id.as_str(), pin.revision))
                .collect(),
            ..Self::default()
        }
    }
    // formal: no decision — Form the fixed Agent, Workspace, Sandbox reference set.
    pub fn profile_references(
        agent: &AgentProfileRef,
        workspace: &WorkspaceProfileRef,
        sandbox: &SandboxProfileRef,
    ) -> Self {
        Self {
            references: BTreeSet::from([
                Pin::agent(agent.id.as_str(), agent.revision),
                Pin::workspace(workspace.id.as_str(), workspace.revision),
                Pin::sandbox(sandbox.id.as_str(), sandbox.revision),
            ]),
            ..Self::default()
        }
    }

    // formal: no decision — Project the three retained default references.
    pub fn defaults(defaults: &PlatformDefaults) -> Self {
        Self::profile_references(
            &defaults.agent_profile,
            &defaults.workspace_profile,
            &defaults.sandbox_profile,
        )
    }

    // formal: no decision — Record the supplied required pin in both sets.
    pub fn strict(pin: Pin) -> Self {
        Self {
            references: BTreeSet::from([pin.clone()]),
            required: BTreeSet::from([pin]),
            ..Self::default()
        }
    }
    // formal: no decision — Append the supplied guard in order.
    pub fn guard(&mut self, collection: &'static str, filter: Document) {
        self.guards.push((collection, filter));
    }
    // formal: blocked — MongoDB supplies the aggregate fence, revision existence and guarded pin receipts. | rules::draft_pin_read
    pub async fn check(
        &mut self,
        reader: &ProfilePinAdmission<'_>,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        let db = reader.database;
        for (collection, filter) in &self.guards {
            if majority_collection::<Document>(db, collection)
                .find_one(filter.clone())
                .session(&mut *session)
                .await?
                .is_none()
            {
                return Ok(false);
            }
        }
        for pin in &self.references {
            let aggregate = majority_collection::<Document>(db, pin.aggregate())
                .find_one(doc! {"_id":&pin.id})
                .projection(doc! {"account_erasure_fenced":1})
                .session(&mut *session)
                .await?;
            // Never downgrade a fenced aggregate to an unresolved placeholder
            // merely because erasure has already removed its exact revision.
            let fence = aggregate
                .as_ref()
                .map(|row| row.get_bool("account_erasure_fenced").ok());
            let required = self.required.contains(pin);
            let mut exact_revision = None;
            loop {
                match draft_pin_read(fence, required, exact_revision) {
                    DraftPinRead::ReadRevision => {
                        let exact = majority_collection::<Document>(db, pin.revisions())
                            .find_one(
                                doc! {"profile_id":&pin.id,"revision":i64::from(pin.revision)},
                            )
                            .projection(doc! {"_id":1})
                            .session(&mut *session)
                            .await?
                            .is_some();
                        exact_revision = Some(exact);
                    }
                    DraftPinRead::Refuse => return Ok(false),
                    DraftPinRead::Validate => {
                        self.required.insert(pin.clone());
                        if !pin.available(reader, session).await? {
                            return Ok(false);
                        }
                        break;
                    }
                    DraftPinRead::Unresolved => break,
                }
            }
        }
        Ok(true)
    }
}
