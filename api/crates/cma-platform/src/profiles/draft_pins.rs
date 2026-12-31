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
    pin_admission::ProfilePinAdmission, AgentProfileRef, MarketplaceKind, SandboxProfile,
    SandboxProfileRef, WorkspaceProfile, WorkspaceProfileRef,
};

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pin {
    kind: MarketplaceKind,
    id: String,
    revision: u32,
}
impl Pin {
    // formal: no decision — Carry the supplied kind, identifier and revision into the pin.
    pub(super) fn new(kind: MarketplaceKind, id: &str, revision: u32) -> Self {
        Self {
            kind,
            id: id.into(),
            revision,
        }
    }

    // formal: no decision — Store the supplied ID and revision for this kind.
    pub fn agent(id: &str, revision: u32) -> Self {
        Self::new(MarketplaceKind::Agent, id, revision)
    }
    // formal: no decision — Store the supplied ID and revision for this kind.
    pub fn workspace(id: &str, revision: u32) -> Self {
        Self::new(MarketplaceKind::Workspace, id, revision)
    }
    // formal: no decision — Store the supplied ID and revision for this kind.
    pub fn sandbox(id: &str, revision: u32) -> Self {
        Self::new(MarketplaceKind::Sandbox, id, revision)
    }
    // formal: core — Project the aggregate name for the pin's kind. | rules::marketplace_fork_guard_collections
    fn aggregate(&self) -> &'static str {
        crate::rules::marketplace_fork_guard_collections(self.kind).0
    }
    // formal: core — Project the revision name for the pin's kind. | rules::marketplace_fork_guard_collections
    fn revisions(&self) -> &'static str {
        crate::rules::marketplace_fork_guard_collections(self.kind).1
    }
    // formal: no decision — Dispatch the exact pin to its kind's existing reader.
    async fn available(
        &self,
        reader: &ProfilePinAdmission<'_>,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        match self.kind {
            MarketplaceKind::Agent => reader.agent(&self.id, self.revision, None, session).await,
            MarketplaceKind::Workspace => {
                reader
                    .workspace(&self.id, self.revision, None, session)
                    .await
            }
            MarketplaceKind::Sandbox => {
                reader.sandbox(&self.id, self.revision, None, session).await
            }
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

#[cfg(test)]
mod fork_transaction_tests {
    use super::*;
    use crate::profiles::{
        draft_admission::{Error, Mutation},
        marketplace_mongo_write::{insert_fork, MarketplaceForkTransaction},
        mongo_marketplace::{marketplace_fork_guards, ForkInsert},
        MarketplaceError,
    };
    use mongodb::{Client, Database};
    use std::sync::Mutex;

    struct RecordedFork {
        pin: Pin,
        aggregate: &'static str,
        revision: &'static str,
        aggregate_guard: Document,
        revision_guard: Document,
        insert: Document,
        calls: Mutex<usize>,
    }

    #[async_trait::async_trait]
    impl MarketplaceForkTransaction for RecordedFork {
        async fn insert(
            &self,
            _: &Client,
            database: &Database,
            pins: Pins,
            mutation: &Mutation,
        ) -> Result<Option<Document>, Error> {
            *self.calls.lock().unwrap() += 1;
            assert_eq!(database.name(), "fork_fixture");
            assert!(pins.required == BTreeSet::from([self.pin.clone()]));
            assert!(pins.references == pins.required);
            assert_eq!(
                pins.guards,
                [
                    (self.aggregate, self.aggregate_guard.clone()),
                    (self.revision, self.revision_guard.clone()),
                ]
            );
            let Mutation::Insert {
                collection,
                document,
            } = mutation
            else {
                panic!("expected the original insert operation");
            };
            assert_eq!(collection.name(), self.aggregate);
            assert_eq!(document, &self.insert);
            Err(Error::ReferenceUnavailable)
        }
    }

    #[tokio::test]
    async fn marketplace_fork_delivers_ordered_guards_to_the_transaction_port() {
        let client = Client::with_uri_str("mongodb://127.0.0.1:27017")
            .await
            .unwrap();
        let database = client.database("fork_fixture");
        for (kind, id, aggregate, revision) in [
            (
                MarketplaceKind::Agent,
                "agp_source",
                "agent_profiles",
                "agent_profile_revisions",
            ),
            (
                MarketplaceKind::Workspace,
                "wkp_source",
                "workspace_profiles",
                "workspace_profile_revisions",
            ),
            (
                MarketplaceKind::Sandbox,
                "sbp_source",
                "sandbox_profiles",
                "sandbox_profile_revisions",
            ),
        ] {
            let collection = database.collection(aggregate);
            let (aggregate_guard, revision_guard) = marketplace_fork_guards(id, 23, 19);
            let document = doc! {"_id": "fork_fixture", "source_revision": 23_i64};
            let port = RecordedFork {
                pin: Pin::new(kind, id, 23),
                aggregate,
                revision,
                aggregate_guard: aggregate_guard.clone(),
                revision_guard: revision_guard.clone(),
                insert: document.clone(),
                calls: Mutex::default(),
            };
            let result = insert_fork(
                &port,
                &client,
                ForkInsert {
                    collection: &collection,
                    source_kind: kind,
                    source_id: id,
                    source_revision: 23,
                    aggregate_guard,
                    revision_guard,
                    document,
                },
            )
            .await;
            assert_eq!(result, Err(MarketplaceError::NotFound));
            assert_eq!(*port.calls.lock().unwrap(), 1);
        }
    }
}
