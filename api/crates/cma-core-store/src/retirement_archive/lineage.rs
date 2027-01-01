//! Recover lineage from retained authoritative records, including removed Agents.

use std::collections::BTreeSet;

use layer2_core::sandbox::{store::SandboxStoreError, AgentCreationProvenance, AgentLogKind};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Database,
};

use super::lineage_rules::{
    archive_lineage_agent, archive_lineage_creation_binds, archive_lineage_fits,
    archive_lineage_same_sandbox, LineageAgent, LineageStep,
};
use super::selection_rules::archive_rows_absent;
use super::{Result, REFUSED};
use crate::{agent_access_requests, agent_log_codec::read_entry, sandbox_storage::read_record};

/// The application's reader of one Agent creation provenance row.
pub type ProvenanceReader =
    fn(&Document) -> std::result::Result<AgentCreationProvenance, SandboxStoreError>;

/// The identities that an archive follows for one Sandbox.
pub struct Lineage<'a> {
    pub ids: &'a mut BTreeSet<String>,
    pub agents: &'a mut BTreeSet<String>,
}

impl Lineage<'_> {
    // formal: core — Add an Agent and its resources and refuse a lineage over the limit. | retirement_archive::lineage_rules::archive_lineage_fits
    pub fn add(&mut self, agent: String, resources: [Option<String>; 2]) -> Result<()> {
        self.ids.insert(agent.clone());
        self.agents.insert(agent);
        self.ids.extend(resources.into_iter().flatten());
        self.require_size()
    }

    // formal: core — Refuse a lineage over the limit. | retirement_archive::lineage_rules::archive_lineage_fits
    fn require_size(&self) -> Result<()> {
        if archive_lineage_fits(self.ids.len()) {
            Ok(())
        } else {
            Err(REFUSED)
        }
    }

    /// Follow every retained record of this Sandbox.
    // formal: blocked — Follow provenance, access requests, operations and creation entries in this order. | Awaited MongoDB driver | The first refusal ends the order; each reader checks its own rows by lineage_rules. | store::retirement_archive::tests::full_archive_reconstructs_home_conversations_and_ledgers_before_gate_release
    pub async fn extend(
        &mut self,
        db: &Database,
        sandbox: &str,
        session: &mut ClientSession,
        read_provenance: ProvenanceReader,
    ) -> Result<()> {
        self.follow_provenance(db, sandbox, session, read_provenance)
            .await?;
        self.follow_access_requests(db, sandbox, session).await?;
        self.follow_agent_rows(db, sandbox, session).await?;
        self.follow_creation_entries(db, session).await?;
        self.refuse_foreign_parent(db, sandbox, session).await
    }

    // Provenance outlives deleted resources. Resolve those Agent IDs explicitly;
    // never let disappearance of the live aggregate hide retained child history.
    // formal: core — Take the Agent and the resources of every provenance row of this Sandbox. | retirement_archive::lineage_rules::archive_lineage_same_sandbox
    async fn follow_provenance(
        &mut self,
        db: &Database,
        sandbox: &str,
        session: &mut ClientSession,
        read_provenance: ProvenanceReader,
    ) -> Result<()> {
        let mut provenance = db
            .collection::<Document>("agent_creation_provenance")
            .find(doc! {"record.sandbox_id":sandbox})
            .session(&mut *session)
            .await
            .map_err(|_| REFUSED)?;
        while provenance
            .advance(&mut *session)
            .await
            .map_err(|_| REFUSED)?
        {
            let row = provenance.deserialize_current().map_err(|_| REFUSED)?;
            let value = read_provenance(&row).map_err(|_| REFUSED)?;
            if !archive_lineage_same_sandbox(value.sandbox_id.as_str(), sandbox) {
                return Err(REFUSED);
            }
            self.add(
                value.agent_id.to_string(),
                [
                    Some(value.workspace_id.to_string()),
                    Some(value.worktree_id.to_string()),
                ],
            )?;
        }
        Ok(())
    }

    // formal: core — Take the requester and its resources from every access request of this Sandbox. | retirement_archive::lineage_rules::archive_lineage_fits
    async fn follow_access_requests(
        &mut self,
        db: &Database,
        sandbox: &str,
        session: &mut ClientSession,
    ) -> Result<()> {
        let mut requests = db
            .collection::<Document>("agent_access_requests")
            .find(doc! {"record.requester.sandbox_id":sandbox})
            .session(&mut *session)
            .await
            .map_err(|_| REFUSED)?;
        while requests.advance(&mut *session).await.map_err(|_| REFUSED)? {
            let row = requests.deserialize_current().map_err(|_| REFUSED)?;
            let value = agent_access_requests::read(&row, read_record).map_err(|_| REFUSED)?;
            self.add(
                value.requester.agent_id.to_string(),
                [
                    Some(value.requester.creation.workspace_id.to_string()),
                    Some(value.requester.creation.worktree_id.to_string()),
                ],
            )?;
        }
        Ok(())
    }

    // formal: core — Take the Agent of every operation and reuse binding of this Sandbox. | retirement_archive::lineage_rules::archive_lineage_agent
    async fn follow_agent_rows(
        &mut self,
        db: &Database,
        sandbox: &str,
        session: &mut ClientSession,
    ) -> Result<()> {
        for (name, required) in [
            ("agent_lifecycle_operations", false),
            ("agent_reuse_bindings", true),
        ] {
            let mut cursor = db
                .collection::<Document>(name)
                .find(doc! {"sandbox_id":sandbox})
                .session(&mut *session)
                .await
                .map_err(|_| REFUSED)?;
            while cursor.advance(&mut *session).await.map_err(|_| REFUSED)? {
                let row = cursor.deserialize_current().map_err(|_| REFUSED)?;
                self.take_agent(row.get("agent_id"), required)?;
            }
        }
        Ok(())
    }

    /// Take the Agent that a retained row names.
    // formal: core — Take a named Agent, skip a permitted absence and refuse every other value. | retirement_archive::lineage_rules::archive_lineage_agent
    pub fn take_agent(&mut self, stored: Option<&Bson>, required: bool) -> Result<()> {
        let (kind, agent) = lineage_agent(stored);
        match (archive_lineage_agent(kind, required), agent) {
            (LineageStep::Take, Some(agent)) => self.add(agent.to_owned(), [None, None]),
            (LineageStep::Skip, _) => self.require_size(),
            _ => Err(REFUSED),
        }
    }

    // Older removed Agents may retain their creation log but no provenance row.
    // A typed Created entry binds them to the retained Workspace/Worktree closure.
    // formal: core — Take the Agent of every creation entry in a followed Workspace and Worktree. | retirement_archive::lineage_rules::archive_lineage_creation_binds
    async fn follow_creation_entries(
        &mut self,
        db: &Database,
        session: &mut ClientSession,
    ) -> Result<()> {
        let resources: Vec<_> = self.ids.iter().cloned().collect();
        let mut logs = db
            .collection::<Document>("agent_log")
            .find(doc! {
                "record.kind.type":"created", "$or":[
                    {"record.kind.workspace_id":{"$in":&resources}},
                    {"record.kind.worktree_id":{"$in":&resources}}
                ]
            })
            .session(&mut *session)
            .await
            .map_err(|_| REFUSED)?;
        while logs.advance(&mut *session).await.map_err(|_| REFUSED)? {
            let row = logs.deserialize_current().map_err(|_| REFUSED)?;
            let entry = read_entry(&row).map_err(|_| REFUSED)?;
            self.take_creation(entry.agent_id.as_str(), entry.seq, &entry.kind)?;
        }
        Ok(())
    }

    /// Take the Agent of one creation entry.
    // formal: core — Require a first creation entry whose Workspace and Worktree are already followed. | retirement_archive::lineage_rules::archive_lineage_creation_binds
    pub fn take_creation(&mut self, agent: &str, sequence: u64, kind: &AgentLogKind) -> Result<()> {
        let AgentLogKind::Created {
            workspace_id,
            worktree_id,
        } = kind
        else {
            return Err(REFUSED);
        };
        if !archive_lineage_creation_binds(
            sequence,
            self.ids.contains(workspace_id.as_str()),
            self.ids.contains(worktree_id.as_str()),
        ) {
            return Err(REFUSED);
        }
        self.add(agent.to_owned(), [None, None])
    }

    // Never let stale/contradictory provenance sweep another extant parent in.
    // formal: core — Refuse the archive when the server finds a followed Agent that still lives in another Sandbox. | retirement_archive::selection_rules::archive_rows_absent
    async fn refuse_foreign_parent(
        &self,
        db: &Database,
        sandbox: &str,
        session: &mut ClientSession,
    ) -> Result<()> {
        let foreign = db
            .collection::<Document>("agents")
            .find_one(foreign_parent_filter(self.agents, sandbox))
            .session(&mut *session)
            .await
            .map_err(|_| REFUSED)?;
        if archive_rows_absent(foreign.is_some()) {
            Ok(())
        } else {
            Err(REFUSED)
        }
    }
}

/// Name the stored type of an Agent field and borrow its text.
// formal: blocked — Name the stored type of an Agent field. | BSON value | The verifier does not see the value; the test stores every relevant type. | retirement_archive_lineage::only_a_text_names_an_agent
pub fn lineage_agent(stored: Option<&Bson>) -> (LineageAgent, Option<&str>) {
    match stored {
        None => (LineageAgent::Missing, None),
        Some(Bson::Null) => (LineageAgent::Null, None),
        Some(Bson::String(agent)) => (LineageAgent::Text, Some(agent)),
        Some(_) => (LineageAgent::Other, None),
    }
}

/// Ask for a followed Agent whose stored Sandbox is another one.
// formal: no decision — Ask for the followed Agents whose stored Sandbox differs in either place.
pub fn foreign_parent_filter(agents: &BTreeSet<String>, sandbox: &str) -> Document {
    let agents: Vec<_> = agents.iter().cloned().collect();
    doc! {
        "_id":{"$in":agents},"$or":[{"sandbox_id":{"$ne":sandbox}},{"record.sandbox_id":{"$ne":sandbox}}]
    }
}
