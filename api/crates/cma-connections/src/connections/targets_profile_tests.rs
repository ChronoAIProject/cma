use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use cma_types::{Authorization, SandboxProfileId};
use layer2_core::profiles::{
    EnvironmentVariable, InMemoryProfileStore, ModelAccess, ProfileCapacityBounds,
    ProfileVisibility, PublicValueScanError, PublicValueScanner, SandboxProfile,
    SandboxProfileContent, SandboxProfileRef, SandboxProfileStore,
};

use super::{
    access_tests::UnusedProvenance,
    launch_tests::{LaunchLookup, UnusedAccessRequests},
    resource_tests::ResourceReads,
    Caller, Capability, ConnectionError, ConnectionTarget, ConnectionTargets, ServiceId,
    StoredConnectionTargets, SubjectId,
};
use crate::{
    ConnectionBaselineLookup, ConnectionProfileFacts, ConnectionProfileLookup,
    ConnectionServiceProfile,
};

const NOW: &str = "2026-12-30T00:00:00Z";

#[derive(Debug)]
struct EmptyConfiguration;

#[async_trait::async_trait]
impl PublicValueScanner for EmptyConfiguration {
    async fn scan(&self, variables: &[EnvironmentVariable]) -> Result<(), PublicValueScanError> {
        assert!(variables.is_empty());
        Ok(())
    }
}

#[derive(Default)]
struct PolicyReads {
    reads: AtomicUsize,
    unavailable: bool,
}

#[async_trait::async_trait]
impl ConnectionBaselineLookup for PolicyReads {
    async fn baseline_services(&self) -> Result<Vec<ServiceId>, ConnectionError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if self.unavailable {
            return Err(ConnectionError::Unavailable);
        }
        Ok(vec![ServiceId::new("api-baseline")])
    }
}

impl ConnectionServiceProfile for SandboxProfileContent {
    fn services_for_baseline(&self, baseline: &[ServiceId]) -> Vec<ServiceId> {
        self.connection_services_for_grants(&self.credential_services(baseline))
    }

    fn services_for_grants(&self, grants: &[ServiceId]) -> Vec<ServiceId> {
        self.connection_services_for_grants(grants)
    }
}

#[async_trait::async_trait]
impl ConnectionProfileLookup for InMemoryProfileStore {
    async fn profile(
        &self,
        id: &SandboxProfileId,
    ) -> Result<Option<ConnectionProfileFacts>, ConnectionError> {
        Ok(self
            .sandbox_profile(id)
            .await
            .unwrap()
            .map(|profile| ConnectionProfileFacts {
                id: profile.id,
                owner: profile.owner,
                public: profile.visibility == ProfileVisibility::Public,
                retired: profile.retired_at.is_some(),
            }))
    }

    async fn revision(
        &self,
        id: &SandboxProfileId,
        revision: u32,
    ) -> Result<Option<Box<dyn ConnectionServiceProfile>>, ConnectionError> {
        Ok(self
            .sandbox_profile_revision(id, revision)
            .await
            .unwrap()
            .map(|revision| Box::new(revision.content) as Box<dyn ConnectionServiceProfile>))
    }
}

fn profile(id: &str, visibility: ProfileVisibility) -> SandboxProfile {
    SandboxProfile {
        internal: false,
        availability: Default::default(),
        id: SandboxProfileId(id.into()),
        owner: SubjectId::new("owner"),
        name: "Connection test profile".into(),
        description: String::new(),
        visibility,
        forked_from: None,
        uses_count: 0,
        draft: SandboxProfileContent {
            cpu_millis: 1000,
            memory_mib: 1024,
            runtime_image: None,
            service_scopes: vec![ServiceId::new("api-pinned")],
            agent_provider: Default::default(),
            model_access: ModelAccess::OwnCredentials,
            max_workspaces: 1,
            max_agents_per_workspace: 1,
            workspace_profiles: Vec::new(),
            software_install_commands: Vec::new(),
            environment_variables: Vec::new(),
        },
        draft_version: 1,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        retired_at: None,
    }
}

async fn publish(store: &InMemoryProfileStore, profile: &SandboxProfile) {
    let bounds = ProfileCapacityBounds {
        min_cpu_millis: 100,
        max_cpu_millis: 2000,
        min_memory_mib: 128,
        max_memory_mib: 4096,
    };
    store
        .publish_sandbox_profile(
            &profile.id,
            profile.draft_version,
            NOW.into(),
            bounds,
            &EmptyConfiguration,
        )
        .await
        .unwrap();
}

fn targets(
    profiles: Arc<InMemoryProfileStore>,
    policy: Arc<PolicyReads>,
) -> StoredConnectionTargets {
    StoredConnectionTargets {
        provenance: Arc::new(UnusedProvenance),
        access_requests: Arc::new(UnusedAccessRequests),
        resources: Arc::new(ResourceReads::new([])),
        sandbox_profiles: profiles,
        launches: Arc::new(LaunchLookup::default()),
        baseline: policy,
    }
}

async fn services(
    targets: &StoredConnectionTargets,
    owner: &str,
    capability: Capability,
    id: &SandboxProfileId,
    revision: u32,
) -> Result<Vec<ServiceId>, ConnectionError> {
    targets
        .services(
            &Caller {
                subject: SubjectId::new(owner),
                authorization: Authorization::new([capability]),
            },
            &ConnectionTarget::SandboxProfile {
                profile: SandboxProfileRef::new(id.clone(), revision),
            },
        )
        .await
}

#[tokio::test]
async fn profile_target_pins_the_exact_revision_and_reads_policy_only_after_selection() {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let mut profile = profile("profile", ProfileVisibility::Private);
    profiles
        .create_sandbox_profile(profile.clone())
        .await
        .unwrap();
    publish(&profiles, &profile).await;
    profile.draft_version = 2;
    profile.draft.service_scopes = vec![ServiceId::new("api-later")];
    profiles
        .save_sandbox_draft(1, profile.clone())
        .await
        .unwrap();
    publish(&profiles, &profile).await;

    let policy = Arc::new(PolicyReads::default());
    let targets = targets(profiles, policy.clone());
    assert_eq!(
        services(&targets, "owner", Capability::CreateSandbox, &profile.id, 3).await,
        Err(ConnectionError::NotFound)
    );
    assert_eq!(policy.reads.load(Ordering::SeqCst), 0);
    assert_eq!(
        services(&targets, "owner", Capability::CreateSandbox, &profile.id, 1).await,
        Ok(vec![
            ServiceId::new("api-pinned"),
            ServiceId::new("api-baseline"),
            ServiceId::new("cma:codex-subscription"),
        ])
    );
    assert_eq!(policy.reads.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn profile_target_checks_create_capability_current_visibility_and_retirement() {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let private = profile("private", ProfileVisibility::Private);
    let public = profile("public", ProfileVisibility::Public);
    for row in [&private, &public] {
        profiles.create_sandbox_profile(row.clone()).await.unwrap();
        publish(&profiles, row).await;
    }
    let policy = Arc::new(PolicyReads::default());
    let targets = targets(profiles.clone(), policy.clone());

    assert_eq!(
        services(
            &targets,
            "owner",
            Capability::UseOwnSandboxes,
            &private.id,
            1
        )
        .await,
        Err(ConnectionError::Forbidden)
    );
    assert_eq!(
        services(&targets, "other", Capability::CreateSandbox, &private.id, 1).await,
        Err(ConnectionError::NotFound)
    );
    assert_eq!(policy.reads.load(Ordering::SeqCst), 0);
    assert!(
        services(&targets, "other", Capability::CreateSandbox, &public.id, 1)
            .await
            .is_ok()
    );
    profiles
        .retire_sandbox_profile(&public.id, &public.owner, NOW.into())
        .await
        .unwrap();
    for owner in ["other", "owner"] {
        assert_eq!(
            services(&targets, owner, Capability::CreateSandbox, &public.id, 1).await,
            Err(ConnectionError::NotFound)
        );
    }
    assert_eq!(policy.reads.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn profile_target_distinguishes_an_unavailable_baseline_from_a_missing_revision() {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let profile = profile("unavailable-policy", ProfileVisibility::Private);
    profiles
        .create_sandbox_profile(profile.clone())
        .await
        .unwrap();
    publish(&profiles, &profile).await;
    let policy = Arc::new(PolicyReads {
        unavailable: true,
        ..PolicyReads::default()
    });
    let targets = targets(profiles, policy.clone());

    assert_eq!(
        services(&targets, "owner", Capability::CreateSandbox, &profile.id, 2).await,
        Err(ConnectionError::NotFound)
    );
    assert_eq!(policy.reads.load(Ordering::SeqCst), 0);
    assert_eq!(
        services(&targets, "owner", Capability::CreateSandbox, &profile.id, 1).await,
        Err(ConnectionError::Unavailable)
    );
    assert_eq!(policy.reads.load(Ordering::SeqCst), 1);
}
