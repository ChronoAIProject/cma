use crate::browser_control_rules::{
    BrowserControlIdentity, BrowserControlObservation, BrowserKeyRead, BrowserTakeover,
    ControlAccess, ControlFeature, ControlReceipt, IncarnationCheck, browser_control_access,
    browser_control_feature, browser_control_incarnation, browser_control_key,
    browser_control_observation, browser_control_receipt, browser_control_replayed,
    browser_takeover,
};
use crate::browser_service::AgentBrowserService;
use cma_runtime_wire::{
    AgentSlot,
    browser_control::{BrowserControlReceipt, BrowserControlRequest},
};
use layer2_core::resource_access::{
    AccessError, AccessPurpose, AuthorizedResource, CallerContext, ResourceAccessError,
    ResourceCapability,
};
use layer2_core::sandbox::{
    Sandbox,
    agent_browser_control::{
        BrowserControlCommand, BrowserControlSelection, BrowserControlState, BrowserControlView,
    },
    agent_environment::{AgentEnvironment, EnvironmentAvailability, EnvironmentFeature},
    agent_filesystem::{AgentFileError, BrowserCallError},
    task_experience::TaskExperienceCapability,
};
use layer2_core::{AgentId, Caller};
use sha2::{Digest, Sha256};
use std::time::SystemTime;

impl AgentBrowserService<'_> {
    // formal: core — Require the exact browser capability, preserve the first error and revalidate before returning. | crate::browser_control_rules::browser_control_access
    pub async fn browser_control(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        credential: Option<&str>,
        agent_id: &AgentId,
        selection: BrowserControlSelection,
    ) -> Result<BrowserControlView, AgentFileError> {
        let access = browser_control_access(
            selection.command == BrowserControlCommand::Status,
            selection.operation_id.is_some(),
        );
        let (capability, purpose) = match access {
            ControlAccess::History => (ResourceCapability::ViewHistory, AccessPurpose::Read),
            ControlAccess::OperationStatus => {
                (ResourceCapability::ManageSharing, AccessPurpose::Read)
            }
            ControlAccess::Mutation => (
                ResourceCapability::ManageSharing,
                AccessPurpose::Mutation {
                    started_at: SystemTime::now(),
                },
            ),
        };
        let authorized = self
            .effects
            .authorize(caller, context, credential, agent_id, capability, purpose)
            .await?;
        let sandbox = &authorized.snapshot.lineage.sandbox;
        let incarnation = AgentEnvironment::incarnation(agent_id, sandbox);
        let incarnation = match browser_control_incarnation(
            incarnation.as_deref(),
            &selection.runtime_incarnation,
        ) {
            IncarnationCheck::Missing => return Err(AgentFileError::NotReady),
            IncarnationCheck::Conflict => return Err(AgentFileError::Conflict),
            IncarnationCheck::Current => incarnation.ok_or(AgentFileError::NotReady)?,
        };
        let key = browser_control_key(access, None);
        let key = if key == BrowserKeyRead::Parse {
            let parsed = selection
                .client_key
                .as_ref()
                .is_some_and(|value| uuid::Uuid::parse_str(value).is_ok());
            browser_control_key(access, Some(parsed))
        } else {
            key
        };
        if key == BrowserKeyRead::Refuse {
            return Err(AgentFileError::Invalid);
        }
        let actor = format!(
            "{:x}",
            Sha256::digest(format!(
                "{}\0{}\0{}",
                caller.subject,
                context
                    .map(|value| value.credential.credential_id.as_str())
                    .unwrap_or("personal"),
                selection.client_key.as_deref().unwrap_or_default()
            ))
        );
        let request = control_request(sandbox, agent_id, actor, selection)?;
        if !request.valid() {
            return Err(AgentFileError::Invalid);
        }
        self.effects
            .finish(&authorized, agent_id, capability)
            .await?;
        let bypass = matches!(
            request.command,
            BrowserControlCommand::Status | BrowserControlCommand::Return
        );
        let takeover = browser_takeover(bypass, None);
        let takeover = if takeover == BrowserTakeover::ReadPermission {
            let permitted = self
                .effects
                .permits(&caller.subject, TaskExperienceCapability::BrowserTakeover);
            browser_takeover(bypass, Some(permitted))
        } else {
            takeover
        };
        if takeover == BrowserTakeover::RecoverExisting {
            let lookup = BrowserControlRequest {
                command: BrowserControlCommand::Status,
                expected_revision: None,
                lease_token: None,
                input: None,
                ..request.clone()
            };
            let recovered = self.send_browser_control(sandbox, &lookup).await;
            self.effects
                .finish(&authorized, agent_id, capability)
                .await?;
            match recovered {
                Ok(receipt)
                    if browser_control_replayed(
                        request.expected_revision,
                        receipt.control.operation_revision,
                        receipt.control.revision,
                    ) => {}
                Ok(_) | Err(AgentFileError::Conflict) => {
                    return Err(ResourceAccessError::Access(AccessError::Forbidden).into());
                }
                Err(error) => return Err(error),
            }
        }
        let receipt = self.send_browser_control(sandbox, &request).await?;
        self.effects
            .finish(&authorized, agent_id, capability)
            .await?;
        Ok(BrowserControlView {
            agent_id: agent_id.to_string(),
            runtime_incarnation: incarnation,
            context_id: receipt.context_id,
            control: receipt.control,
        })
    }

    // formal: core — Advance through adapter support, permission and availability before observing control. | crate::browser_control_rules::browser_control_feature
    pub(crate) async fn browser_control_feature(
        &self,
        authorized: &AuthorizedResource,
        agent_id: &AgentId,
        browser: &EnvironmentFeature,
    ) -> Result<EnvironmentFeature, AgentFileError> {
        let feature = |state, reason, writable| EnvironmentFeature {
            state,
            reason,
            scope: "agent_browser",
            writable,
        };
        let adapter = self.effects.runtime().is_some();
        let unsupported = matches!(browser.state, EnvironmentAvailability::Unsupported);
        let available = matches!(browser.state, EnvironmentAvailability::Available);
        let plan = browser_control_feature(adapter, unsupported, None, available);
        let plan = if plan == ControlFeature::CheckPermission {
            let manage = authorized
                .decision
                .allows(ResourceCapability::ManageSharing);
            browser_control_feature(adapter, unsupported, Some(manage), available)
        } else {
            plan
        };
        match plan {
            ControlFeature::Unsupported => return Ok(EnvironmentFeature::unsupported()),
            ControlFeature::Forbidden => {
                return Ok(feature(
                    EnvironmentAvailability::Forbidden,
                    "browser_owner_required",
                    false,
                ));
            }
            ControlFeature::Disabled => {
                return Ok(feature(
                    EnvironmentAvailability::NotEnabled,
                    "browser_not_available",
                    false,
                ));
            }
            ControlFeature::Observe => {}
            ControlFeature::CheckPermission => unreachable!("permission was read"),
        }
        let feature = self
            .observe_control_feature(&authorized.snapshot.lineage.sandbox, agent_id)
            .await?;
        self.effects
            .finish(authorized, agent_id, ResourceCapability::ViewDetails)
            .await?;
        Ok(feature)
    }

    // formal: core — Return the original supported, unsupported or unknown control view. | crate::browser_control_rules::browser_control_observation
    pub(crate) async fn observe_control_feature(
        &self,
        sandbox: &Sandbox,
        agent_id: &AgentId,
    ) -> Result<EnvironmentFeature, AgentFileError> {
        let feature = |state, reason, writable| EnvironmentFeature {
            state,
            reason,
            scope: "agent_browser",
            writable,
        };
        let mut request = control_request(
            sandbox,
            agent_id,
            "capability".into(),
            BrowserControlSelection {
                runtime_incarnation: String::new(),
                context_id: String::new(),
                client_id: "capability".into(),
                client_key: None,
                command: BrowserControlCommand::Status,
                operation_id: None,
                expected_revision: None,
                lease_token: None,
                input: None,
            },
        )?;
        request.context_id = None;
        let result = self.send_browser_control(sandbox, &request).await;
        let known = result
            .as_ref()
            .is_ok_and(|value| value.control.state != BrowserControlState::Unknown);
        let unsupported = matches!(result, Err(AgentFileError::Unsupported));
        Ok(match browser_control_observation(known, unsupported) {
            BrowserControlObservation::Available => feature(
                EnvironmentAvailability::Available,
                "exclusive_browser_control",
                true,
            ),
            BrowserControlObservation::Unsupported => EnvironmentFeature::unsupported(),
            BrowserControlObservation::Unknown => feature(
                EnvironmentAvailability::TemporarilyUnavailable,
                "browser_control_unknown",
                false,
            ),
        })
    }

    // formal: core — Carry the same runtime failure, then check the exact receipt in the original order. | crate::browser_control_rules::browser_control_receipt
    async fn send_browser_control(
        &self,
        sandbox: &Sandbox,
        request: &BrowserControlRequest,
    ) -> Result<BrowserControlReceipt, AgentFileError> {
        if !sandbox.status.accepts_work() {
            return Err(AgentFileError::NotReady);
        }
        let runtime = self.effects.runtime().ok_or(AgentFileError::Unsupported)?;
        let receipt = runtime
            .control(sandbox, request)
            .await
            .map_err(|error| match error {
                BrowserCallError::File(error) => error,
                BrowserCallError::Unsupported | BrowserCallError::ContractMismatch => {
                    AgentFileError::Unsupported
                }
                BrowserCallError::Rejected | BrowserCallError::IdentityConflict => {
                    AgentFileError::Conflict
                }
                BrowserCallError::Other => AgentFileError::Unavailable,
            })?;
        let expected = BrowserControlIdentity {
            agent: &request.agent_id.0,
            boot: &request.boot_id,
            context: request.context_id.as_deref(),
            operation: request.operation_id.as_deref(),
        };
        let classify = |valid, context| {
            browser_control_receipt(
                expected,
                &receipt.agent_id.0,
                &receipt.boot_id,
                &receipt.context_id,
                receipt.control.operation_id.as_deref(),
                valid,
                context,
            )
        };
        if classify(None, None) != ControlReceipt::CheckStatus {
            return Err(AgentFileError::Conflict);
        }
        let status = receipt.control.valid();
        if classify(Some(status), None) != ControlReceipt::CheckContext {
            return Err(AgentFileError::Conflict);
        }
        let context = uuid::Uuid::parse_str(&receipt.context_id).is_ok();
        if classify(Some(status), Some(context)) != ControlReceipt::Accept {
            return Err(AgentFileError::Conflict);
        }
        Ok(receipt)
    }
}

// formal: no decision — Carry the retained runtime binding and original selection into the request.
fn control_request(
    sandbox: &Sandbox,
    agent_id: &AgentId,
    actor: String,
    selection: BrowserControlSelection,
) -> Result<BrowserControlRequest, AgentFileError> {
    let binding = sandbox.runtime.as_ref().ok_or(AgentFileError::NotReady)?;
    Ok(BrowserControlRequest {
        sandbox_id: sandbox.id.to_string(),
        runtime_generation: binding
            .provision_generation
            .ok_or(AgentFileError::NotReady)?,
        boot_id: binding.boot_id.clone().ok_or(AgentFileError::NotReady)?,
        agent_id: AgentSlot(agent_id.to_string()),
        context_id: Some(selection.context_id),
        actor,
        client_id: selection.client_id,
        command: selection.command,
        operation_id: selection.operation_id,
        expected_revision: selection.expected_revision,
        lease_token: selection.lease_token,
        input: selection.input,
    })
}
