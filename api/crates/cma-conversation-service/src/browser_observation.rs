use crate::{
    browser_control_rules::{ControlAccess, IncarnationCheck, browser_control_access, browser_control_incarnation},
    browser_observation_rules::{BrowserEnable, BrowserObservationAction, BrowserProbe, ObservationIdentity, ObservationReceipt, browser_enable_permission, browser_feature_probe, browser_observation_action, browser_observation_receipt, browser_observer_spelling},
    browser_service::AgentBrowserService,
};
use cma_runtime_wire::{AgentSlot, browser::{BrowserObservation, BrowserOperation, BrowserRequest, BrowserState}};
use layer2_core::{AgentId, Caller};
use layer2_core::resource_access::{AccessError, AccessPurpose, AuthorizedResource, CallerContext, ResourceAccessError, ResourceCapability};
use layer2_core::sandbox::{
    Sandbox, SandboxStatus,
    agent_environment::{AgentEnvironment, BrowserObservationView, BrowserSelection, EnvironmentAvailability, EnvironmentFeature},
    agent_filesystem::{AgentFileError, BrowserCallError},
    task_experience::TaskExperienceCapability,
};
use sha2::{Digest, Sha256};
use std::time::SystemTime;

impl AgentBrowserService<'_> {
    // formal: core — Keep exact Agent authority and the ordered browser operation plan. | crate::browser_observation_rules::browser_observation_action
    pub async fn browser_observation(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        credential: Option<&str>,
        agent_id: &AgentId,
        selection: BrowserSelection,
    ) -> Result<BrowserObservationView, AgentFileError> {
        let BrowserSelection {
            runtime_incarnation: expected_incarnation,
            observer,
            context_id,
            enabled,
            release,
        } = selection;
        let observer = observer.as_deref();
        let context_id = context_id.as_deref();
        let access = browser_control_access(enabled.is_none(), false);
        let (capability, purpose) = match access {
            ControlAccess::Mutation => (ResourceCapability::ManageSharing, AccessPurpose::Mutation { started_at: SystemTime::now() }),
            _ => (ResourceCapability::ViewHistory, AccessPurpose::Read),
        };
        let authorized = self.effects
            .authorize(caller, context, credential, agent_id, capability, purpose)
            .await?;
        let sandbox = &authorized.snapshot.lineage.sandbox;
        let incarnation = AgentEnvironment::incarnation(agent_id, sandbox);
        let incarnation = match browser_control_incarnation(incarnation.as_deref(), &expected_incarnation) {
            IncarnationCheck::Missing => return Err(AgentFileError::NotReady),
            IncarnationCheck::Conflict => return Err(AgentFileError::Conflict),
            IncarnationCheck::Current => incarnation.ok_or(AgentFileError::NotReady)?,
        };
        if observer.is_some_and(|value| !browser_observer_spelling(value.as_bytes()))
            || context_id.is_some_and(|value| uuid::Uuid::parse_str(value).is_err())
        {
            return Err(AgentFileError::Invalid);
        }
        let action = browser_observation_action(enabled, release, observer.is_some());
        let operation = match action {
            BrowserObservationAction::SetEnabled(true) => BrowserOperation::Enable,
            BrowserObservationAction::SetEnabled(false) => BrowserOperation::Disable,
            BrowserObservationAction::Release => BrowserOperation::Release,
            BrowserObservationAction::Observe => BrowserOperation::Observe,
            BrowserObservationAction::Status => BrowserOperation::Status,
        };
        let enable = browser_enable_permission(action, None);
        let enable = if enable == BrowserEnable::CheckPermission {
            let current = self.effects.permits(&caller.subject, TaskExperienceCapability::DesktopEnable);
            browser_enable_permission(action, Some(current))
        } else {
            enable
        };
        if enable == BrowserEnable::Refuse {
            self.effects.finish(&authorized, agent_id, capability).await?;
            return Err(ResourceAccessError::Access(AccessError::Forbidden).into());
        }
        if !sandbox.status.accepts_work() {
            return Ok(BrowserObservationView {
                agent_id: agent_id.to_string(),
                runtime_incarnation: incarnation,
                observation: BrowserObservation::idle(BrowserState::Paused),
            });
        }
        let scoped_observer = observer.map(|value| {
            let identity = format!(
                "{}\0{}\0{}",
                caller.subject,
                context
                    .map(|value| value.credential.credential_id.as_str())
                    .unwrap_or("personal"),
                value
            );
            format!("{:x}", Sha256::digest(identity))
        });
        let observation = self
            .read_browser(
                sandbox,
                agent_id,
                operation,
                scoped_observer,
                context_id.map(str::to_owned),
            )
            .await?;
        self.effects.finish(&authorized, agent_id, capability).await?;
        Ok(BrowserObservationView {
            agent_id: agent_id.to_string(),
            runtime_incarnation: incarnation,
            observation,
        })
    }

    // formal: core — Require history, preserve the original runtime observation and finish only when reached. | crate::browser_observation_rules::browser_feature_probe
    pub(crate) async fn browser_feature(
        &self,
        authorized: &AuthorizedResource,
        agent_id: &AgentId,
    ) -> Result<EnvironmentFeature, AgentFileError> {
        let feature = |state, reason| EnvironmentFeature {
            state,
            reason,
            scope: "agent_browser",
            writable: false,
        };
        if !authorized.decision.allows(ResourceCapability::ViewHistory) {
            return Ok(feature(
                EnvironmentAvailability::Forbidden,
                "view_history_required",
            ));
        }
        let sandbox = &authorized.snapshot.lineage.sandbox;
        let observes_runtime = browser_feature_probe(
            self.effects.runtime().is_some(), sandbox.status == SandboxStatus::Active,
        ) == BrowserProbe::Runtime;
        let feature = self.observe_browser_feature(sandbox, agent_id).await;
        // The release fence for runtime I/O requires an active Sandbox. The
        // paused and unsupported branches report the authorized snapshot alone.
        if observes_runtime {
            self.effects.finish(authorized, agent_id, ResourceCapability::ViewDetails)
                .await?;
        }
        Ok(feature)
    }

    // formal: core — Select unsupported, paused or the original browser status observation. | crate::browser_observation_rules::browser_feature_probe
    pub(crate) async fn observe_browser_feature(
        &self,
        sandbox: &Sandbox,
        agent_id: &AgentId,
    ) -> EnvironmentFeature {
        let feature = |state, reason| EnvironmentFeature {
            state,
            reason,
            scope: "agent_browser",
            writable: false,
        };
        match browser_feature_probe(
            self.effects.runtime().is_some(), sandbox.status == SandboxStatus::Active,
        ) {
            BrowserProbe::Unsupported => return EnvironmentFeature::unsupported(),
            BrowserProbe::Paused => return feature(EnvironmentAvailability::TemporarilyUnavailable, "browser_paused"),
            BrowserProbe::Runtime => {}
        }
        let observed = self
            .read_browser(sandbox, agent_id, BrowserOperation::Status, None, None)
            .await;
        match observed {
            Ok(value) => match value.state {
                BrowserState::Live | BrowserState::Loading | BrowserState::Ready => {
                    feature(EnvironmentAvailability::Available, "enabled_agent_browser")
                }
                BrowserState::NotEnabled => feature(
                    EnvironmentAvailability::NotEnabled,
                    "explicit_enablement_required",
                ),
                BrowserState::Unsupported => EnvironmentFeature::unsupported(),
                BrowserState::Paused => feature(
                    EnvironmentAvailability::TemporarilyUnavailable,
                    "browser_paused",
                ),
                BrowserState::Disconnected => feature(
                    EnvironmentAvailability::TemporarilyUnavailable,
                    "browser_disconnected",
                ),
            },
            Err(AgentFileError::Unsupported) => EnvironmentFeature::unsupported(),
            Err(_) => feature(
                EnvironmentAvailability::TemporarilyUnavailable,
                "browser_disconnected",
            ),
        }
    }

    // formal: core — Verify the exact peer receipt before returning the held observation. | crate::browser_observation_rules::browser_observation_receipt
    async fn read_browser(
        &self,
        sandbox: &Sandbox,
        agent_id: &AgentId,
        operation: BrowserOperation,
        observer: Option<String>,
        context_id: Option<String>,
    ) -> Result<BrowserObservation, AgentFileError> {
        let Some(adapter) = self.effects.runtime() else {
            return Ok(BrowserObservation::idle(BrowserState::Unsupported));
        };
        let binding = sandbox.runtime.as_ref().ok_or(AgentFileError::NotReady)?;
        let request = BrowserRequest {
            sandbox_id: sandbox.id.to_string(),
            runtime_generation: binding.provision_generation.ok_or(AgentFileError::NotReady)?,
            boot_id: binding.boot_id.clone().ok_or(AgentFileError::NotReady)?,
            agent_id: AgentSlot(agent_id.to_string()),
            operation,
            observer,
            context_id,
        };
        let receipt = adapter.observe(sandbox, &request).await.map_err(|error| match error {
            BrowserCallError::File(error) => error,
            BrowserCallError::Unsupported | BrowserCallError::ContractMismatch => AgentFileError::Unsupported,
            BrowserCallError::Rejected => AgentFileError::Conflict,
            BrowserCallError::IdentityConflict | BrowserCallError::Other => AgentFileError::Unavailable,
        })?;
        let expected = ObservationIdentity {
            agent: &request.agent_id.0,
            boot: &request.boot_id,
            context: request.context_id.as_deref(),
        };
        let observed = ObservationIdentity {
            agent: &receipt.agent_id.0,
            boot: &receipt.boot_id,
            context: receipt.observation.context_id.as_deref(),
        };
        if browser_observation_receipt(expected, observed, None, false, false) != ObservationReceipt::Validate {
            return Err(AgentFileError::Conflict);
        }
        let valid = receipt.observation.valid();
        let idle = matches!(receipt.observation.state,
            BrowserState::Paused | BrowserState::NotEnabled | BrowserState::Unsupported);
        if browser_observation_receipt(expected, observed, Some(valid), receipt.observation.frame.is_some(), idle)
            != ObservationReceipt::Accept
        {
            return Err(AgentFileError::Conflict);
        }
        Ok(receipt.observation)
    }
}
