//! Compose verified deployment evidence with the durable owner canary store.
use super::*;
use crate::config::{runtime_canary, RuntimeConfig};
use crate::store::runtime_canary::{
    CanaryLane, CanaryPolicy, CanaryWriteError, FreshCanaryGrant, FreshCanaryRedemption,
    PrepareCanaryGrant, PreparedCanaryRedemption, RevokeCanaryGrant,
};
use cma_sandbox_ops::runtime_canary_admission::{
    configure_runtime_canary, dispatch_runtime_canary, fresh_runtime_canary, grant_runtime_canary,
    redeem_runtime_canary,
};
use cma_sandbox_ops::runtime_canary_admission_rules::{
    RuntimeCanaryDesktop, RuntimeCanaryLane, RuntimeCanaryRedemption,
};
use layer1_public::rest::runtime_canary::{
    CanaryGrantRequest, CanaryGrantView, CanaryPolicyRequest, CanaryPolicyView,
    CanaryRedeemRequest, CanaryRefusal, CanaryRevokeRequest, RuntimeCanaryService,
};

pub(crate) struct Canaries {
    lifecycle: Arc<InlineAgentLifecycle>,
    catalog: runtime_canary::Catalog,
    scope: runtime_canary::WriteScope,
    catalog_sha256: String,
    owner_scope_sha256: String,
}

impl Canaries {
    pub(crate) fn new(
        config: &RuntimeConfig,
        lifecycle: Arc<InlineAgentLifecycle>,
    ) -> Result<Self, String> {
        let catalog = config.runtime_canary_releases.clone();
        let scope = config.runtime_canary_writes.clone();
        Ok(Self {
            lifecycle,
            catalog_sha256: catalog.fingerprint()?,
            owner_scope_sha256: scope.fingerprint()?,
            catalog,
            scope,
        })
    }
}

#[async_trait]
impl RuntimeCanaryService for Canaries {
    // formal: blocked — Bind the original canary request and retain the Store receipt. | canary Store and REST request | cma_sandbox_ops::runtime_canary_admission::configure_runtime_canary | lifecycle_validation::canary_configure_preserves_closed_before_write
    async fn configure(
        &self,
        request: CanaryPolicyRequest,
    ) -> Result<CanaryPolicyView, CanaryRefusal> {
        let expected_revision = request.expected_revision;
        let revision =
            configure_runtime_canary(request.open, self.scope.enabled(), |open| async move {
                CanaryPolicy::configure(
                    &self.lifecycle.operations.database(),
                    expected_revision,
                    open,
                    self.catalog_sha256.clone(),
                    self.owner_scope_sha256.clone(),
                )
                .await
                .map_err(refusal)
            })
            .await?
            .ok_or(CanaryRefusal::Closed)?;
        tracing::info!(parent: None, open = request.open, "runtime canary policy changed");
        Ok(CanaryPolicyView { revision })
    }

    // formal: blocked — Bind the original canary request and retain the Store receipt. | canary Store and REST request | cma_sandbox_ops::runtime_canary_admission::grant_runtime_canary | lifecycle_validation::canary_grant_reads_then_prepares_then_writes
    async fn grant(&self, request: CanaryGrantRequest) -> Result<CanaryGrantView, CanaryRefusal> {
        let store = &self.lifecycle.operations;
        let grant = grant_runtime_canary(
            request,
            |request| {
                self.catalog
                    .fresh_release(&self.scope, &request.owner, &request.release_key)
                    .map(|release| FreshCanaryGrant {
                        lane: lane(release.lane),
                        release: release.into(),
                        catalog_sha256: self.catalog_sha256.clone(),
                        owner_scope_sha256: self.owner_scope_sha256.clone(),
                    })
            },
            |request, fresh| {
                let expires = mongodb::bson::DateTime::parse_rfc3339_str(&request.expires_at)
                    .map_err(|_| CanaryRefusal::Invalid)?;
                Ok(PrepareCanaryGrant {
                    owner: request.owner,
                    expected_revision: request.expected_revision,
                    release_key: request.release_key,
                    policy_revision: request.policy_revision,
                    consent_sha256: request.consent_sha256,
                    expires_at: expires,
                    fresh,
                })
            },
            |prepared| async move {
                store
                    .issue_canary_grant(&store.database(), &prepared)
                    .await
                    .map_err(refusal)
            },
        )
        .await?;
        tracing::info!(parent: None, "runtime canary grant issued");
        Ok(CanaryGrantView {
            grant_id: grant.id,
            revision: grant.revision,
            policy_revision: grant.policy_revision,
        })
    }

    async fn revoke(&self, request: CanaryRevokeRequest) -> Result<CanaryGrantView, CanaryRefusal> {
        let store = &self.lifecycle.operations;
        let grant = store
            .revoke_canary_grant(
                &store.database(),
                &RevokeCanaryGrant {
                    owner: request.owner,
                    release_key: request.release_key,
                    grant_id: request.grant_id,
                    revision: request.expected_revision,
                },
            )
            .await
            .map_err(refusal)?;
        tracing::info!(parent: None, "runtime canary grant revoked");
        Ok(CanaryGrantView {
            grant_id: grant.id,
            revision: grant.revision,
            policy_revision: grant.policy_revision,
        })
    }

    // formal: blocked — Keep the original task queue, readiness, validation and Store order. | task queue and lifecycle Store | cma_sandbox_ops::runtime_canary_admission::redeem_runtime_canary | lifecycle_validation::canary_redemption_reads_then_validates_then_writes
    async fn redeem(
        &self,
        context: &CallerContext,
        key: &str,
        request: CanaryRedeemRequest,
    ) -> Result<AgentLifecycleCreateReceipt, CanaryRefusal> {
        let owner = &context.caller.subject;
        let store = &self.lifecycle.operations;
        let accepted = redeem_runtime_canary(
            self.lifecycle.tasks.is_closed(),
            request,
            || CanaryRefusal::Unavailable,
            async |request: &CanaryRedeemRequest| self.fresh_redemption(owner, request).await,
            |request, fresh| {
                let lifecycle_request = AgentLifecycleCreateRequest {
                    name: request.name,
                    title_mode: None,
                    initial_message: Some(request.initial_message),
                    template: None,
                    desktop: false,
                    machine_included: false,
                    workspace_id: None,
                    sandbox_id: None,
                    image: None,
                    repository: None,
                    profile: None,
                };
                validate_request(&lifecycle_request).map_err(|_| CanaryRefusal::Invalid)?;
                let input = LifecycleInput {
                    behavior: LifecycleBehavior::PromptRepository,
                    managed_agent_instructions: Some(guidance::managed_v3().to_owned()),
                    setup_message: Some(validation::setup_message(&lifecycle_request)),
                    request: lifecycle_request,
                    resolved_image: None,
                    capacity: None,
                    sandbox_availability: Default::default(),
                    capabilities: context.caller.authorization.iter().collect(),
                    actor: Some(context.actor.clone()),
                };
                Ok(PreparedCanaryRedemption {
                    owner: owner.clone(),
                    key: key.to_owned(),
                    grant_id: request.grant_id,
                    release_key: request.release_key,
                    policy_revision: request.policy_revision,
                    fresh,
                    input,
                })
            },
            |prepared| async move {
                store
                    .redeem_canary(&store.database(), prepared)
                    .await
                    .map_err(refusal)
            },
        )
        .await?;
        let redemption = match &accepted {
            CreateResult::Created(id) => RuntimeCanaryRedemption::Created(id.as_str()),
            CreateResult::Existing(row) => RuntimeCanaryRedemption::Retained(row.id.as_str()),
        };
        let id = dispatch_runtime_canary(
            redemption,
            || tracing::info!(parent: None, "runtime canary admission committed"),
            async |id: &str| {
                store
                    .resume_connection(owner, id)
                    .await
                    .map_err(|_| CanaryRefusal::Unavailable)
            },
            |id| self.lifecycle.spawn_worker(id.to_owned()),
        )
        .await?;
        Ok(AgentLifecycleCreateReceipt {
            id,
            status: "provisioning".into(),
        })
    }
}

impl Canaries {
    // formal: blocked — Admit the exact authorized release using its original desktop capability observation. | Desktop provider and deployment catalog | cma_sandbox_ops::runtime_canary_admission::fresh_runtime_canary | lifecycle_validation::canary_redemption_probes_only_the_original_desktop_release
    async fn fresh_redemption(
        &self,
        owner: &SubjectId,
        request: &CanaryRedeemRequest,
    ) -> Option<FreshCanaryRedemption> {
        let release = self
            .catalog
            .fresh_release(&self.scope, owner, &request.release_key);
        let release = fresh_runtime_canary(
            release,
            |selected| match selected.lane {
                runtime_canary::Lane::Agent => RuntimeCanaryLane::Agent,
                runtime_canary::Lane::DebianDesktop => RuntimeCanaryLane::DebianDesktop,
            },
            |selected| async move {
                use layer2_core::sandbox::desktop_creation::DesktopAvailability;
                let desktop = self.lifecycle.desktop.as_ref()?;
                let capability = desktop
                    .canary_capability(&selected.image.uri, selected.capacity)
                    .await;
                Some(match capability.state {
                    DesktopAvailability::Available => RuntimeCanaryDesktop::Available,
                    DesktopAvailability::Unsupported => RuntimeCanaryDesktop::Unsupported,
                    DesktopAvailability::TemporarilyUnavailable => {
                        RuntimeCanaryDesktop::TemporarilyUnavailable
                    }
                })
            },
        )
        .await?;
        Some(FreshCanaryRedemption {
            lane: lane(release.lane),
            policy_revision: request.policy_revision,
            catalog_sha256: self.catalog_sha256.clone(),
            owner_scope_sha256: self.owner_scope_sha256.clone(),
            release: release.into(),
        })
    }
}

fn lane(lane: runtime_canary::Lane) -> CanaryLane {
    match lane {
        runtime_canary::Lane::Agent => CanaryLane::Agent,
        runtime_canary::Lane::DebianDesktop => CanaryLane::DebianDesktop,
    }
}

// formal: blocked — Project the original Store error and translate the proved public refusal. | runtime canary Store error and REST DTO | cma_sandbox_ops::runtime_canary_admission_rules::runtime_canary_write_refusal | lifecycle_validation::canary_write_refusals_keep_the_original_public_dispositions
fn refusal(error: CanaryWriteError) -> CanaryRefusal {
    use cma_sandbox_ops::runtime_canary_admission_rules::{
        runtime_canary_write_refusal, RuntimeCanaryRefusal as Refusal,
        RuntimeCanaryWriteFailure as Failure,
    };
    let failure = match error {
        CanaryWriteError::Closed => Failure::Closed,
        CanaryWriteError::Refused => Failure::Refused,
        CanaryWriteError::OwnerUnavailable => Failure::OwnerUnavailable,
        CanaryWriteError::Store(_) => Failure::Store,
        CanaryWriteError::Driver(_) => Failure::Driver,
        CanaryWriteError::Unresolved => Failure::Unresolved,
    };
    match runtime_canary_write_refusal(failure) {
        Refusal::Closed => CanaryRefusal::Closed,
        Refusal::Conflict => CanaryRefusal::Conflict,
        Refusal::Forbidden => CanaryRefusal::Forbidden,
        Refusal::Unavailable => CanaryRefusal::Unavailable,
    }
}
