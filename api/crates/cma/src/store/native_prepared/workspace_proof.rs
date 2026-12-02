//! Optional envelope evidence. Older writers may drop it; absence always means replay.
use super::{model, record_bson, Record};
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::{RuntimeBinding, SandboxHome, SandboxStoreError, WarmSandbox};
use layer3_adapter::wire::v4::{InitializeWorkspaceRequest, InitializeWorkspaceResponse};
use layer3_adapter::{
    SetupReceipt, WorkspaceReceipt, WorkspaceRequest, WorkspaceSetupRequest, WorkspaceSource,
};
use mongodb::bson::Document;
use serde::{Deserialize, Serialize};

pub(super) const FIELD: &str = "workspace_completion_v1";
const PREPARATION_ORIGINATING_FENCE: u64 = 1;

#[cfg(test)]
mod tests {
    use super::*;
    use layer3_adapter::wire::v4::{
        CommandPlan, InitializeWorkspacePayload, InitializeWorkspaceReceipt, MutationProvenance,
        PublishedWorkspace, RuntimeIdentity, WorkspacePlan,
    };

    #[test]
    fn initialization_uses_the_preparation_origin_at_any_write_fence() {
        let document = crate::store::native_prepared::tests::unsettled_ready_doc();
        let record = super::super::read(&document).unwrap().payload;
        let runtime = record.runtime.as_ref().unwrap();
        let workspace = &record.workspaces[0];
        let execution = record.plan.execution;
        let operation = |origin| {
            DeterministicKeyTree::new(
                record.id.as_str(),
                format!("native-preparation:{}", record.id),
                origin,
            )
            .supervisor_operation_key("initialize-workspace")
            .to_string()
        };
        let mut request = InitializeWorkspaceRequest::new_v4(
            1,
            InitializeWorkspacePayload {
                rt_op_id: operation(1),
                workspace: WorkspacePlan {
                    workspace_id: workspace.id.to_string(),
                    name: "workspace".into(),
                    source: WorkspaceSource::Init,
                    clone_depth: execution.clone_depth,
                    repository_connection_id: None,
                },
                setup: CommandPlan {
                    commands: Vec::new(),
                    timeout_seconds: execution.command_timeout_seconds,
                    total_timeout_seconds: execution.total_timeout_seconds,
                    output_limit_bytes: layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
                },
            },
            MutationProvenance {
                originating_fence: 1,
                workspace_id: None,
                runtime: RuntimeIdentity {
                    sandbox_id: record.id.to_string(),
                    generation: runtime.provision_generation.unwrap(),
                    boot_id: runtime.boot_id.clone().unwrap(),
                    home_identity: record
                        .home
                        .as_ref()
                        .unwrap()
                        .attachment()
                        .unwrap()
                        .identity()
                        .unwrap(),
                },
            },
        );
        let mut response = InitializeWorkspaceResponse {
            authority_fence: 1,
            receipt: InitializeWorkspaceReceipt {
                rt_op_id: operation(1),
                workspace: PublishedWorkspace {
                    workspace_id: workspace.id.to_string(),
                    name: "workspace".into(),
                    path: "/home/cma/workspace".into(),
                    resolved_commit: workspace.resolved_commit.clone().unwrap(),
                    source_commit: None,
                },
                setup_commands: Vec::new(),
            },
        };
        NativePreparedWorkspaceProof::initialized(&record, &request, response.clone()).unwrap();
        request.authority_fence = 3;
        response.authority_fence = 3;
        NativePreparedWorkspaceProof::initialized(&record, &request, response.clone()).unwrap();
        request.provenance.as_mut().unwrap().workspace_id = Some(workspace.id.to_string());
        assert!(
            NativePreparedWorkspaceProof::initialized(&record, &request, response.clone()).is_err()
        );
        request.provenance.as_mut().unwrap().workspace_id = None;
        request.provenance.as_mut().unwrap().originating_fence = 2;
        request.request.rt_op_id = operation(2);
        response.receipt.rt_op_id = operation(2);
        assert!(NativePreparedWorkspaceProof::initialized(&record, &request, response).is_err());
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NativePreparedWorkspaceProof {
    contract_version: u16,
    plan_sha256: String,
    runtime: RuntimeBinding,
    home: Box<SandboxHome>,
    pub(crate) prepare: WorkspaceReceipt,
    pub(crate) setup: Option<SetupReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    initialization: Option<InitializedWorkspace>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InitializedWorkspace {
    request: InitializeWorkspaceRequest,
    response: InitializeWorkspaceResponse,
}

impl InitializedWorkspace {
    fn completion(
        &self,
        record: &WarmSandbox,
        runtime: &RuntimeBinding,
        home: &SandboxHome,
        prepare: WorkspaceRequest,
        setup: WorkspaceSetupRequest,
    ) -> Result<(WorkspaceReceipt, SetupReceipt), SandboxStoreError> {
        let invalid = || model::corrupt("prepared Workspace initialization evidence changed");
        let provenance = self.request.provenance.as_ref().ok_or_else(invalid)?;
        let payload = &self.request.request;
        let workspace = &self.response.receipt.workspace;
        let attachment = home.attachment().ok_or_else(invalid)?;
        let home_identity = attachment.identity().map_err(|_| invalid())?;
        let effect_id = DeterministicKeyTree::new(
            record.id.as_str(),
            format!("native-preparation:{}", record.id),
            PREPARATION_ORIGINATING_FENCE,
        )
        .supervisor_operation_key("initialize-workspace");
        if provenance.originating_fence != PREPARATION_ORIGINATING_FENCE
            || self.request.authority_fence < PREPARATION_ORIGINATING_FENCE
            || provenance.runtime.sandbox_id != record.id.as_str()
            || Some(provenance.runtime.generation) != runtime.provision_generation
            || provenance.runtime.generation == 0
            || !runtime.valid_boot_id()
            || runtime.boot_id.as_deref() != Some(provenance.runtime.boot_id.as_str())
            || provenance.runtime.home_identity != home_identity
            || provenance.workspace_id.is_some()
            || payload.rt_op_id != effect_id.as_str()
            || payload.workspace.workspace_id != prepare.workspace_id
            || payload.workspace.name != prepare.name
            || payload.workspace.source != prepare.source
            || payload.workspace.clone_depth != prepare.clone_depth
            || payload.workspace.repository_connection_id.is_some()
            || payload.setup.commands != setup.commands
            || payload.setup.timeout_seconds != setup.timeout_seconds
            || payload.setup.total_timeout_seconds != setup.total_timeout_seconds
            || payload.setup.output_limit_bytes != setup.output_limit_bytes
            || self.response.authority_fence != self.request.authority_fence
            || self.response.receipt.rt_op_id != payload.rt_op_id
            || workspace.workspace_id != prepare.workspace_id
            || workspace.name != prepare.name
            || workspace.source_commit.is_some()
            || !self.response.receipt.setup_commands.is_empty()
        {
            return Err(invalid());
        }

        // The guarded transfer consumes these completion details. Keep the
        // exact fenced response as the durable source of both.
        Ok((
            WorkspaceReceipt {
                operation_id: prepare.operation_id,
                request_sha256: prepare.request_sha256,
                workspace_id: workspace.workspace_id.clone(),
                name: workspace.name.clone(),
                path: workspace.path.clone(),
                resolved_commit: workspace.resolved_commit.clone(),
                source_commit: None,
            },
            SetupReceipt {
                operation_id: setup.operation_id,
                request_sha256: setup.request_sha256,
                workspace_id: setup.workspace_id,
                commands: Vec::new(),
            },
        ))
    }
}

pub(crate) fn requests(
    record: &WarmSandbox,
) -> Result<(WorkspaceRequest, WorkspaceSetupRequest), SandboxStoreError> {
    let [workspace] = record.workspaces.as_slice() else {
        return Err(model::corrupt("workspace proof has no exact workspace"));
    };
    let [plan] = record.plan.workspaces.as_slice() else {
        return Err(model::corrupt("workspace proof has no exact plan"));
    };
    if plan.profile.content.workspace_name().ok().as_deref() != Some("workspace")
        || !matches!(&plan.profile.content.location, layer2_core::profiles::WorkspaceLocation::Directory { name } if name == "workspace")
        || !plan.profile.content.preparation_commands().is_empty()
        || !plan.profile.content.credential_commands().is_empty()
    {
        return Err(model::corrupt("workspace proof is outside empty defaults"));
    }
    let execution = record.plan.execution;
    Ok((
        WorkspaceRequest::with_clone_depth(
            format!("workspace:{}:prepare:v1", workspace.id),
            workspace.id.to_string(),
            "workspace",
            WorkspaceSource::Init,
            execution.clone_depth,
        ),
        WorkspaceSetupRequest::with_timeouts(
            format!("workspace:{}:setup:v1", workspace.id),
            workspace.id.to_string(),
            "workspace",
            vec![],
            execution.command_timeout_seconds,
            execution.total_timeout_seconds,
            layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
        ),
    ))
}

impl NativePreparedWorkspaceProof {
    /// Call only with the actual successful receipt returned by preparation.
    pub(crate) fn prepared(
        record: &WarmSandbox,
        receipt: WorkspaceReceipt,
    ) -> Result<Self, SandboxStoreError> {
        let proof = Self {
            contract_version: 1,
            plan_sha256: model::digest(&record.plan)?,
            runtime: record
                .runtime
                .clone()
                .ok_or_else(|| model::corrupt("workspace proof runtime missing"))?,
            home: record
                .home
                .clone()
                .ok_or_else(|| model::corrupt("workspace proof home missing"))?,
            prepare: receipt,
            setup: None,
            initialization: None,
        };
        proof.validate(record)?;
        Ok(proof)
    }

    pub(crate) fn completed(
        &self,
        record: &WarmSandbox,
        receipt: SetupReceipt,
    ) -> Result<Self, SandboxStoreError> {
        let mut proof = self.clone();
        proof.setup = Some(receipt);
        proof.validate(record)?;
        Ok(proof)
    }

    pub(crate) fn initialized(
        record: &WarmSandbox,
        request: &InitializeWorkspaceRequest,
        response: InitializeWorkspaceResponse,
    ) -> Result<Self, SandboxStoreError> {
        let (prepare_request, setup_request) = requests(record)?;
        let runtime = record
            .runtime
            .clone()
            .ok_or_else(|| model::corrupt("workspace proof runtime missing"))?;
        let home = record
            .home
            .clone()
            .ok_or_else(|| model::corrupt("workspace proof home missing"))?;
        let initialization = InitializedWorkspace {
            request: request.clone(),
            response,
        };
        let (prepare, setup) =
            initialization.completion(record, &runtime, &home, prepare_request, setup_request)?;
        let proof = Self {
            contract_version: 2,
            plan_sha256: model::digest(&record.plan)?,
            runtime,
            home,
            prepare,
            setup: Some(setup),
            initialization: Some(initialization),
        };
        proof.validate(record)?;
        Ok(proof)
    }

    pub(super) fn initialization_fence(&self) -> Option<u64> {
        self.initialization
            .as_ref()
            .map(|initialization| initialization.response.authority_fence)
    }

    pub(crate) fn validate(&self, record: &WarmSandbox) -> Result<(), SandboxStoreError> {
        let (prepare, setup) = requests(record)?;
        let workspace = &record.workspaces[0];
        if !matches!(
            (self.contract_version, self.initialization.as_ref()),
            (1, None) | (2, Some(_))
        ) || self.plan_sha256 != model::digest(&record.plan)?
            || record.runtime.as_ref() != Some(&self.runtime)
            || record.home.as_ref() != Some(&self.home)
            || self.runtime.boot_id.is_none()
            || self.home.released
            || self
                .home
                .native_pool
                .as_ref()
                .is_none_or(|native| native.cleaned || native.claim.is_none())
            || self.prepare.operation_id != prepare.operation_id
            || self.prepare.request_sha256 != prepare.request_sha256
            || self.prepare.workspace_id != prepare.workspace_id
            || self.prepare.name != prepare.name
            || self.prepare.path != "/home/cma/workspace"
            || workspace.resolved_commit.as_ref() != Some(&self.prepare.resolved_commit)
            || !matches!(self.prepare.resolved_commit.len(), 40 | 64)
            || !self
                .prepare
                .resolved_commit
                .bytes()
                .all(|b| b.is_ascii_hexdigit())
            || self.setup.is_some() != workspace.setup_ready
            || self.setup.as_ref().is_some_and(|receipt| {
                receipt.operation_id != setup.operation_id
                    || receipt.request_sha256 != setup.request_sha256
                    || receipt.workspace_id != setup.workspace_id
                    || !receipt.commands.is_empty()
            })
        {
            return Err(model::corrupt(
                "workspace completion proof does not match preparation",
            ));
        }
        if let Some(initialization) = &self.initialization {
            let (expected_prepare, expected_setup) =
                initialization.completion(record, &self.runtime, &self.home, prepare, setup)?;
            if self.prepare != expected_prepare || self.setup.as_ref() != Some(&expected_setup) {
                return Err(model::corrupt(
                    "workspace completion proof differs from its initialization receipt",
                ));
            }
        }
        Ok(())
    }
}

pub(super) fn read(
    value: &Document,
    record: &WarmSandbox,
) -> Result<Option<NativePreparedWorkspaceProof>, SandboxStoreError> {
    let Some(value) = value.get(FIELD) else {
        return Ok(None);
    };
    let proof: NativePreparedWorkspaceProof =
        mongodb::bson::deserialize_from_bson(value.clone())
            .map_err(|_| model::corrupt("workspace completion proof is malformed"))?;
    proof.validate(record)?;
    Ok(Some(proof))
}

pub(super) fn document(
    record: &Record,
    proof: Option<&NativePreparedWorkspaceProof>,
) -> Result<Document, SandboxStoreError> {
    let mut value = super::document(record)?;
    if let Some(proof) = proof {
        proof.validate(&record.payload)?;
        value.insert(
            FIELD,
            record_bson(proof).map_err(SandboxStoreError::Corrupt)?,
        );
    }
    Ok(value)
}

pub(super) fn retain(
    value: &mut Document,
    original: &Document,
    record: &Record,
) -> Result<(), SandboxStoreError> {
    if let Some(proof) = read(original, &record.payload)? {
        value.insert(
            FIELD,
            record_bson(&proof).map_err(SandboxStoreError::Corrupt)?,
        );
    }
    Ok(())
}
