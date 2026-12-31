use cma_types::{AgentProfileId, SandboxProfileId, SubjectId, WorkspaceProfileId};

use crate::rules::{
    marketplace_fork_dispatch, marketplace_fork_guard_values, marketplace_fork_initial_values,
    marketplace_use_counter_plan, retirement_write_matched,
};
use mongodb::{
    bson::{doc, Bson, Document},
    Collection,
};

use super::marketplace_support::{
    collections_for_locator, find_public_profile, find_revision, fork_name, store_error,
    MarketplaceReadBackend, StoredProfile,
};
use super::{
    AgentProfile, AgentProfileRef, AgentProfileRevision, ForkedProfile, MarketplaceError,
    MarketplaceKind, MarketplaceLocator, MarketplaceRevision, ProfileStoreError, SandboxProfile,
    SandboxProfileRef, SandboxProfileRevision, WorkspaceProfile, WorkspaceProfileRef,
    WorkspaceProfileRevision,
};

/// The typed fork write and the guards that must hold in its transaction.
pub struct ForkInsert<'a> {
    pub collection: &'a Collection<Document>,
    pub source_kind: MarketplaceKind,
    pub source_id: &'a str,
    pub source_revision: u32,
    pub aggregate_guard: Document,
    pub revision_guard: Document,
    pub document: Document,
}

#[async_trait::async_trait]
pub trait MarketplaceWriteBackend: MarketplaceReadBackend {
    fn encode_fork(&self, fork: &ForkedProfile) -> Result<Document, ProfileStoreError>;
    async fn insert_fork(&self, write: ForkInsert<'_>) -> Result<(), MarketplaceError>;
}

// formal: core — Apply the fork's original identity and initial state before the existing Profile boundary. | rules::marketplace_fork_initial_values
fn create_agent_fork(
    owner: &SubjectId,
    source: AgentProfile,
    revision: AgentProfileRevision,
    now: String,
) -> Result<ForkedProfile, MarketplaceError> {
    let id = AgentProfileId::generate();
    let owner = owner.clone();
    let name = fork_name(&source.name);
    let initial = marketplace_fork_initial_values(
        id,
        owner,
        source.id,
        revision.revision,
        source.description,
        revision.content,
    );
    let profile = AgentProfile {
        internal: initial.internal,
        id: initial.id,
        owner: initial.owner,
        name,
        description: initial.description,
        visibility: initial.visibility,
        forked_from: initial
            .forked_from
            .map(|(id, revision)| AgentProfileRef::new(id, revision)),
        uses_count: initial.uses_count,
        draft: initial.draft,
        draft_version: initial.draft_version,
        created_at: now.clone(),
        updated_at: now,
        retired_at: initial.retired_at,
    };
    profile
        .validate()
        .map_err(|error| store_error(error.into()))?;
    Ok(ForkedProfile::Agent(profile))
}

// formal: core — Apply the fork's original identity and initial state before the existing Profile boundary. | rules::marketplace_fork_initial_values
fn create_workspace_fork(
    owner: &SubjectId,
    source: WorkspaceProfile,
    revision: WorkspaceProfileRevision,
    now: String,
) -> Result<ForkedProfile, MarketplaceError> {
    let id = WorkspaceProfileId::generate();
    let owner = owner.clone();
    let name = fork_name(&source.name);
    let initial = marketplace_fork_initial_values(
        id,
        owner,
        source.id,
        revision.revision,
        source.description,
        revision.content,
    );
    let profile = WorkspaceProfile {
        internal: initial.internal,
        id: initial.id,
        owner: initial.owner,
        name,
        description: initial.description,
        visibility: initial.visibility,
        forked_from: initial
            .forked_from
            .map(|(id, revision)| WorkspaceProfileRef::new(id, revision)),
        uses_count: initial.uses_count,
        draft: initial.draft,
        draft_version: initial.draft_version,
        created_at: now.clone(),
        updated_at: now,
        retired_at: initial.retired_at,
    };
    profile
        .validate()
        .map_err(|error| store_error(error.into()))?;
    Ok(ForkedProfile::Workspace(profile))
}

// formal: core — Apply the fork's original identity and initial state before the existing Profile boundary. | rules::marketplace_fork_initial_values
fn create_sandbox_fork(
    owner: &SubjectId,
    source: SandboxProfile,
    revision: SandboxProfileRevision,
    now: String,
) -> ForkedProfile {
    let id = SandboxProfileId::generate();
    let owner = owner.clone();
    let name = fork_name(&source.name);
    let initial = marketplace_fork_initial_values(
        id,
        owner,
        source.id,
        revision.revision,
        source.description,
        revision.content,
    );
    let profile = SandboxProfile {
        internal: initial.internal,
        availability: Default::default(),
        id: initial.id,
        owner: initial.owner,
        name,
        description: initial.description,
        visibility: initial.visibility,
        forked_from: initial
            .forked_from
            .map(|(id, revision)| SandboxProfileRef::new(id, revision)),
        uses_count: initial.uses_count,
        draft: initial.draft,
        draft_version: initial.draft_version,
        created_at: now.clone(),
        updated_at: now,
        retired_at: initial.retired_at,
    };
    ForkedProfile::Sandbox(profile)
}

// formal: core — Route the actual decoded kinds through the fork rule and encode the original transaction guards. | rules::marketplace_fork_dispatch
pub(super) async fn fork_profile<B: MarketplaceWriteBackend>(
    store: &B,
    owner: &SubjectId,
    locator: &MarketplaceLocator,
    revision: u32,
    now: String,
) -> Result<ForkedProfile, MarketplaceError> {
    let target = collections_for_locator(store, locator);
    let (_, source) = find_public_profile(store, target, locator.as_str()).await?;
    let revision = find_revision::<B>(target, locator.as_str(), revision).await?;
    let (revision_kind, _, source_revision, _) = revision.address();
    let (aggregate_guard, revision_guard) =
        marketplace_fork_guards(locator.as_str(), source_revision, B::SCHEMA_VERSION);
    let kind = marketplace_fork_dispatch(source.kind(), revision_kind);
    let fork = match (kind, source, revision) {
        (
            Some(MarketplaceKind::Agent),
            StoredProfile::Agent(source),
            MarketplaceRevision::Agent(revision),
        ) => create_agent_fork(owner, source, revision, now),
        (
            Some(MarketplaceKind::Workspace),
            StoredProfile::Workspace(source),
            MarketplaceRevision::Workspace(revision),
        ) => create_workspace_fork(owner, source, revision, now),
        (
            Some(MarketplaceKind::Sandbox),
            StoredProfile::Sandbox(source),
            MarketplaceRevision::Sandbox(revision),
        ) => Ok(create_sandbox_fork(owner, source, revision, now)),
        _ => Err(MarketplaceError::Corrupt(
            "marketplace profile and revision kinds disagree".into(),
        )),
    }?;
    let document = store.encode_fork(&fork).map_err(store_error)?;
    store
        .insert_fork(ForkInsert {
            collection: target.profiles,
            source_kind: target.kind,
            source_id: locator.as_str(),
            source_revision,
            aggregate_guard,
            revision_guard,
            document,
        })
        .await?;
    Ok(fork)
}

/// Encode the aggregate and immutable revision guards used by a Marketplace fork.
// formal: core — Carry the verified locator, revision, schema and visibility values into the original BSON predicates. | rules::marketplace_fork_guard_values
pub fn marketplace_fork_guards(id: &str, revision: u32, schema: i64) -> (Document, Document) {
    let plan = marketplace_fork_guard_values(id, revision, schema);
    let aggregate = doc! {
        "_id": plan.id,
        "document_schema_version": plan.schema,
        "visibility": plan.visibility,
        "record.internal": { "$ne": plan.internal },
        "retired_at": Bson::Null,
        "account_erasure_fenced": { "$ne": plan.erasure_fenced },
        "record.id": plan.id,
        "record.visibility": plan.visibility,
        "record.retired_at": Bson::Null,
    };
    let revision = doc! {
        "profile_id": plan.id,
        "revision": plan.revision,
        "document_schema_version": plan.schema,
    };
    (aggregate, revision)
}

/// Encode the existing atomic increment of both retained Profile use counters.
// formal: core — Apply the verified signed bounds and exact mirror fields in one MongoDB update. | rules::marketplace_use_counter_plan
pub fn marketplace_use_counter_write(id: &str, schema: i64) -> (Document, Vec<Document>) {
    let plan = marketplace_use_counter_plan(id, schema);
    let filter = doc! {
        "_id": plan.id,
        "document_schema_version": plan.schema,
        (plan.count_field): { "$type": plan.storage_type, "$gte": plan.initial },
        (plan.mirror_field): { "$type": plan.storage_type, "$gte": plan.initial },
        "$expr": { "$eq": [plan.count_expression, plan.mirror_expression] },
    };
    let increment = doc! {
        "$cond": [
            { "$lt": [plan.count_expression, plan.limit] },
            { "$add": [plan.count_expression, plan.increment] },
            plan.count_expression,
        ]
    };
    let fields = doc! {
        (plan.count_field): &increment,
        (plan.mirror_field): &increment,
    };
    (filter, vec![doc! { "$set": fields }])
}

// formal: core — Apply the exact mirrored update and treat only one matched Profile as success. | rules::retirement_write_matched
pub(super) async fn record_profile_use<B: MarketplaceReadBackend>(
    store: &B,
    locator: &MarketplaceLocator,
) -> Result<(), ProfileStoreError> {
    let target = collections_for_locator(store, locator);
    let (filter, update) = marketplace_use_counter_write(locator.as_str(), B::SCHEMA_VERSION);
    let result = target
        .profiles
        .update_one(filter, update)
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?;
    if retirement_write_matched(result.matched_count) {
        return Ok(());
    }
    let Some(document) = target
        .profiles
        .find_one(doc! { "_id": locator.as_str() })
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?
    else {
        return Err(ProfileStoreError::NotFound);
    };
    validate_stored_profile::<B>(target.kind, &document)?;
    Err(ProfileStoreError::Corrupt(
        "profile use counters cannot be incremented atomically".into(),
    ))
}

fn validate_stored_profile<B: MarketplaceReadBackend>(
    kind: MarketplaceKind,
    document: &mongodb::bson::Document,
) -> Result<(), ProfileStoreError> {
    let result = match kind {
        MarketplaceKind::Agent => B::read_agent(document).map(|_| ()),
        MarketplaceKind::Workspace => B::read_workspace(document).map(|_| ()),
        MarketplaceKind::Sandbox => B::read_sandbox(document).map(|_| ()),
    };
    result.map_err(|error| match error {
        ProfileStoreError::Corrupt(detail) => ProfileStoreError::Corrupt(detail),
        other => ProfileStoreError::Corrupt(other.to_string()),
    })
}
