use std::{collections::BTreeMap, sync::RwLock};

use cma_platform::profiles::{
    marketplace_query::{list_marketplace, read_marketplace},
    marketplace_support::{MarketplaceCollections, MarketplaceReadBackend},
    AgentProfile, AgentProfileRevision, MarketplaceError, MarketplaceLocator, MarketplaceQuery,
    ProfileStoreError, SandboxProfile, SandboxProfileRevision, WorkspaceProfile,
    WorkspaceProfileRevision,
};
use cma_types::{AgentProfileId, StoreError};
use mongodb::{bson::Document, Collection};

struct MarketplaceFixture {
    profiles: Collection<Document>,
    revisions: Collection<Document>,
    held_default_profiles: RwLock<Vec<String>>,
}

#[async_trait::async_trait]
impl MarketplaceReadBackend for MarketplaceFixture {
    const SCHEMA_VERSION: i64 = 7;

    fn collections(&self) -> MarketplaceCollections<'_> {
        let pair = [&self.profiles, &self.revisions];
        MarketplaceCollections {
            agent: pair,
            workspace: pair,
            sandbox: pair,
        }
    }

    fn held_default_profiles(&self) -> &RwLock<Vec<String>> {
        &self.held_default_profiles
    }

    fn require_version(_: &Document) -> Result<(), String> {
        unreachable!("refused reads cannot reach the schema check")
    }

    fn read_agent(_: &Document) -> Result<AgentProfile, ProfileStoreError> {
        unreachable!("refused reads cannot decode a profile")
    }

    fn read_workspace(_: &Document) -> Result<WorkspaceProfile, ProfileStoreError> {
        unreachable!("refused reads cannot decode a profile")
    }

    fn read_sandbox(_: &Document) -> Result<SandboxProfile, ProfileStoreError> {
        unreachable!("refused reads cannot decode a profile")
    }

    fn read_agent_revision(_: &Document) -> Result<AgentProfileRevision, ProfileStoreError> {
        unreachable!("refused reads cannot decode a revision")
    }

    fn read_workspace_revision(
        _: &Document,
    ) -> Result<WorkspaceProfileRevision, ProfileStoreError> {
        unreachable!("refused reads cannot decode a revision")
    }

    fn read_sandbox_revision(_: &Document) -> Result<SandboxProfileRevision, ProfileStoreError> {
        unreachable!("refused reads cannot decode a revision")
    }

    async fn public_display_names(
        &self,
        _: &str,
        _: &[String],
    ) -> Result<BTreeMap<String, String>, StoreError> {
        unreachable!("refused reads cannot query author names")
    }
}

#[tokio::test]
async fn marketplace_refuses_bad_pages_and_held_profiles_before_database_reads() {
    let database =
        mongodb::Client::with_uri_str("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=20")
            .await
            .unwrap()
            .database("marketplace_boundary");
    let backend = MarketplaceFixture {
        profiles: database.collection("profiles"),
        revisions: database.collection("revisions"),
        held_default_profiles: RwLock::new(vec!["agp_held".into()]),
    };
    for (limit, cursor) in [(0, None), (51, None), (1, Some("invalid cursor".into()))] {
        let query = MarketplaceQuery {
            kind: None,
            text: None,
            limit,
            cursor,
        };
        assert!(matches!(
            list_marketplace(&backend, &query).await,
            Err(MarketplaceError::InvalidPage)
        ));
    }
    let held = MarketplaceLocator::Agent(AgentProfileId("agp_held".into()));
    assert!(matches!(
        read_marketplace(&backend, &held).await,
        Err(MarketplaceError::NotFound)
    ));
}
