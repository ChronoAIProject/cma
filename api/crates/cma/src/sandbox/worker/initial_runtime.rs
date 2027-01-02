//! Transfer an exact installation proof while adopting the initial runtime.
use std::time::SystemTime;

use cma_operation_runner::fenced_timeout::provision_bootstrap_inputs::{
    provision_bootstrap_clock, provision_bootstrap_execution, provision_bootstrap_fingerprint,
    provision_bootstrap_home, BootstrapHomeAction, BootstrapHomeObservation,
};
use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
    provision_bootstrap_parent, provision_bootstrap_receipt, provision_bootstrap_request_action,
    provision_bootstrap_send, provision_credential, provision_release_selection,
    provision_runtime_boot, ProvisionBootstrapAuthority, ProvisionBootstrapParentAction,
    ProvisionBootstrapParentObservation, ProvisionBootstrapPlan, ProvisionBootstrapReadback,
    ProvisionBootstrapRefusal, ProvisionBootstrapRequestAction,
    ProvisionBootstrapRequestObservation, ProvisionBootstrapSendAction,
    ProvisionBootstrapSendObservation, ProvisionCredentialAction, ProvisionCredentialObservation,
    ProvisionReleaseAction, ProvisionReleaseSelection,
};
use cma_sandbox_ops::credential_replay::{
    material_owner, MaterialOwner, MaterialOwnerAction, MaterialOwnerObservations,
};
#[cfg(test)]
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::{Sandbox, SandboxCredentialAuthority, SandboxStoreError};
use layer3_adapter::wire::v4::{
    BootstrapRuntimePayload, BootstrapRuntimeRequest, BootstrapRuntimeResponse, CommandPlan,
    CredentialPlan, MutationProvenance, RuntimeIdentity, WorkspacePlan,
};
#[cfg(test)]
use layer3_adapter::WorkspaceSource;
use layer3_adapter::{AdapterError, ReleasedRuntimeImage, RuntimeCredential, RuntimeStatusRequest};

use super::fenced_timeout::{OperationContext, OperationResource, PhaseBError};
use super::{
    native_create::{provider_failure, retry},
    with_confirmed_sandbox_receiver, SandboxWorker,
};
use crate::sandbox::credential::CredentialMaterial;
use crate::store::MongoSandboxStore;

// A lease handoff can cancel the future at any await. Report the last stage
// once, without logging the request, provider error or credential material.
struct ColdBootstrapAttempt {
    attempt: u32,
    op_fence: u64,
    stage: &'static str,
}

impl ColdBootstrapAttempt {
    async fn authorized<F: std::future::Future>(&mut self, effect: F) -> F::Output {
        // The receiver only polls this future after confirming authority.
        self.stage = "bootstrap_call";
        effect.await
    }

    fn lost_receiver(&mut self) -> PhaseBError {
        self.stage = if self.stage == "bootstrap_call" {
            "receiver_lost_during_call"
        } else {
            "receiver_not_confirmed"
        };
        PhaseBError::CustodyLost
    }
}

impl Drop for ColdBootstrapAttempt {
    fn drop(&mut self) {
        if self.stage != "confirmed" {
            tracing::warn!(
                event = "cold_bootstrap_unconfirmed",
                stage = self.stage,
                attempt = self.attempt,
                op_fence = self.op_fence,
                "Cold bootstrap ended without a confirmed receipt"
            );
        }
    }
}

// formal: blocked — Build the original bootstrap request through the admitted boot, Home and execution sequence. | owned Home encoding, exact key formatting and Wire construction | provision_bootstrap_request_action and provision_bootstrap_home keep the actual validation and construction order; provision_bootstrap_execution qualifies the raw stored bounds. The validated Home supplies the exact attachment and Wire status identity. | sandbox::worker::initial_runtime::tests::cold_bootstrap_preserves_admitted_operation_across_takeover
fn cold_bootstrap_request(
    sandbox: &Sandbox,
    ctx: &OperationContext,
    credential: CredentialPlan,
    workspace: WorkspacePlan,
) -> layer3_adapter::Result<BootstrapRuntimeRequest> {
    use ProvisionBootstrapRequestAction as Action;
    use ProvisionBootstrapRequestObservation as Observation;

    let invalid =
        || AdapterError::Rejected("cold bootstrap requires exact create authority".into());
    let lease = &ctx.lease;
    let generation = ctx.runtime_generation;
    let mut observed = Observation::Entry(ProvisionBootstrapAuthority {
        status: sandbox.status,
        parent_sandbox: sandbox.id.as_str(),
        claimed_sandbox: ctx.sandbox_id.as_str(),
        sandbox_resource: matches!(ctx.resource, OperationResource::Sandbox),
        kind: lease.op_kind,
        phase: lease.phase,
        operation_id: &lease.op_id,
        origin_fence: lease.originating_fence(),
        write_fence: lease.op_fence,
        credential_generation: credential.custody_generation,
    });
    loop {
        observed = match provision_bootstrap_request_action(observed) {
            Action::ReadBoot => {
                Observation::Boot(provision_runtime_boot(sandbox.runtime.as_ref(), generation))
            }
            Action::ReadHome(boot_id) => {
                let mut home_observation =
                    BootstrapHomeObservation::Home(sandbox.lifecycle.home.as_deref());
                let target = loop {
                    home_observation = match provision_bootstrap_home(home_observation) {
                        BootstrapHomeAction::Validate(home) => {
                            BootstrapHomeObservation::Validated(home, home.validate(&sandbox.id))
                        }
                        BootstrapHomeAction::ReadAttachment(home) => {
                            BootstrapHomeObservation::Attachment(home.attachment())
                        }
                        BootstrapHomeAction::BuildTarget(attachment) => {
                            BootstrapHomeObservation::Identity(attachment.identity().map(
                                |home_identity| RuntimeStatusRequest {
                                    sandbox_id: sandbox.id.to_string(),
                                    generation,
                                    home_identity,
                                },
                            ))
                        }
                        BootstrapHomeAction::ValidateTarget(target) => {
                            let validated = target.validate().map_err(Into::into);
                            BootstrapHomeObservation::Target(target, validated)
                        }
                        BootstrapHomeAction::InvalidAuthority => break Err(invalid()),
                        BootstrapHomeAction::Refuse(error) => break Err(error),
                        BootstrapHomeAction::Ready(target) => break Ok(target),
                    };
                };
                Observation::Home(boot_id, target)
            }
            Action::ReadExecution(target, boot) => Observation::Execution {
                target,
                boot,
                admitted: provision_bootstrap_execution(sandbox.work.execution.map(|execution| {
                    (
                        execution.command_timeout_seconds,
                        execution.total_timeout_seconds,
                        execution.clone_depth,
                    )
                })),
                planned_depth: workspace.clone_depth,
            },
            Action::Build(target, boot_id, timeout_seconds, total_timeout_seconds) => {
                return Ok(BootstrapRuntimeRequest::new_v4(
                    lease.op_fence,
                    BootstrapRuntimePayload {
                        rt_op_id: ctx.keys().supervisor_operation_key("bootstrap").to_string(),
                        credential,
                        install: CommandPlan {
                            commands: sandbox.profile.content.software_install_commands.clone(),
                            timeout_seconds,
                            total_timeout_seconds,
                            output_limit_bytes: layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
                        },
                        default_workspace: workspace,
                    },
                    MutationProvenance {
                        originating_fence: lease.originating_fence(),
                        runtime: RuntimeIdentity {
                            sandbox_id: target.sandbox_id,
                            generation: target.generation,
                            home_identity: target.home_identity,
                            boot_id: boot_id.to_owned(),
                        },
                        workspace_id: None,
                    },
                ));
            }
            Action::InvalidAuthority => return Err(invalid()),
            Action::Refuse(error) => return Err(error),
        };
    }
}

// formal: blocked — Compare the exact request and returned Bootstrap receipt. | fixed runtime path formatting | The admitted name supplies the absolute /home/cma path. provision_bootstrap_receipt decides authority, source and command qualification and the order of both refusals. | sandbox::worker::initial_runtime::tests::cold_bootstrap_preserves_admitted_operation_across_takeover
fn require_cold_bootstrap_receipt(
    request: &BootstrapRuntimeRequest,
    response: &BootstrapRuntimeResponse,
) -> layer3_adapter::Result<()> {
    let plan = &request.request.default_workspace;
    let runtime_home = layer3_adapter::DEFAULT_HOME_DIRECTORY;
    provision_bootstrap_receipt(
        ProvisionBootstrapPlan {
            fence: request.authority_fence,
            operation: &request.request.rt_op_id,
            workspace: plan,
            path: &format!("{runtime_home}/{}", plan.name),
            command_count: request.request.install.commands.len(),
        },
        ProvisionBootstrapReadback {
            fence: response.authority_fence,
            operation: &response.receipt.rt_op_id,
            workspace: &response.receipt.default_workspace,
            commands: &response.receipt.install_commands,
        },
    )
    .map_err(|refusal| {
        AdapterError::Rejected(
            match refusal {
                ProvisionBootstrapRefusal::Wire => {
                    "runtime bootstrap receipt does not match the admitted operation"
                }
                ProvisionBootstrapRefusal::Startup => {
                    "Bootstrap receipt does not prove the admitted Sandbox startup"
                }
            }
            .into(),
        )
    })
}

pub(super) fn valid_commit(commit: &str) -> bool {
    matches!(commit.len(), 40 | 64) && commit.bytes().all(|byte| byte.is_ascii_hexdigit())
}

// formal: blocked — Read and qualify the original custody material before passing it to Bootstrap. | typed credential checks, fingerprint and local clock | The already-selected material enters the same checked source, connection, grant and expiry sequence. The original secret and route are consumed only after Ready. | sandbox::worker::initial_runtime::tests::cold_bootstrap_passes_only_the_original_supplied_key
pub(super) fn bootstrap_credential(
    sandbox: &Sandbox,
    material: CredentialMaterial,
) -> Result<CredentialPlan, PhaseBError> {
    bootstrap_credential_at(sandbox, material, SystemTime::now)
}

// formal: blocked — Read the clock only for managed delivery and qualify the original custody record. | typed authority checks, local clock and fingerprint | material_owner and the existing credential source/connection rules qualify the original custody; provision_bootstrap_clock and provision_bootstrap_fingerprint interpret the actual raw observations before provision_credential applies the existing margin. | sandbox::worker::initial_runtime::tests::cold_bootstrap_managed_credential_checks_fingerprint_before_expiry
fn bootstrap_credential_at(
    sandbox: &Sandbox,
    material: CredentialMaterial,
    sample: impl Fn() -> SystemTime,
) -> Result<CredentialPlan, PhaseBError> {
    use ProvisionCredentialAction as Action;
    use ProvisionCredentialObservation as Observation;

    use crate::sandbox::credential::material_source;
    let actual = MaterialOwner {
        owner: material.owner.as_str(),
        sandbox: material.sandbox_id.as_str(),
    };
    let expected = MaterialOwner {
        owner: sandbox.owner.as_str(),
        sandbox: sandbox.id.as_str(),
    };
    let same_source = material_owner(
        &actual,
        &expected,
        MaterialOwnerObservations {
            source: Some((
                material_source(&material.source),
                material_source(&sandbox.credential.source),
            )),
            material: None,
            connection: None,
        },
    ) == MaterialOwnerAction::ReadMaterial;
    let mut action = provision_credential(Observation::Material {
        sandbox: (material.sandbox_id.as_str(), sandbox.id.as_str()),
        owner: (material.owner.as_str(), sandbox.owner.as_str()),
        same_source,
        generation: material.authority.generation,
    });
    loop {
        action = match action {
            Action::ValidateSource => {
                provision_credential(Observation::Source(material.matches_source()))
            }
            Action::ValidateConnection => provision_credential(Observation::Connection(
                material.matches_connection(sandbox),
                material.source.is_managed(),
            )),
            Action::ReadExpiry => {
                let now = provision_bootstrap_clock(
                    sample()
                        .duration_since(SystemTime::UNIX_EPOCH)
                        .map(|elapsed| elapsed.as_secs()),
                );
                let expiry = layer2_core::seconds_from_rfc3339(&material.authority.expires_at);
                provision_credential(Observation::Expiry(expiry, now))
            }
            Action::ReadGrant { expires, now } => {
                let expected =
                    layer2_core::profiles::content_digest(&sandbox.credential.effective_reaches());
                provision_credential(Observation::Grant {
                    expires,
                    now,
                    margin: super::CREDENTIAL_EXPIRY_MARGIN.as_secs(),
                    actual: &material.authority.grant_fingerprint,
                    expected: provision_bootstrap_fingerprint(
                        expected.as_ref().map(String::as_str),
                    ),
                })
            }
            Action::Ready => {
                return Ok(CredentialPlan {
                    value: RuntimeCredential::new(material.value.expose()),
                    custody_generation: Some(material.authority.generation),
                    github_route: material.github_route,
                });
            }
            Action::Refuse => return Err(PhaseBError::Fatal),
            Action::Expiring => return Err(PhaseBError::CreateCredentialExpiry),
        };
    }
}

/// The immutable profile keeps the qualified image selected by this creation
/// operation even after the released runtime advances.
pub(super) fn managed_desktop_creation_release(
    sandbox: &Sandbox,
) -> Option<layer3_adapter::ReleasedRuntime> {
    let image = sandbox
        .trigger_machine_image()
        .or(sandbox.profile.content.runtime_image.as_deref())?
        .to_owned();
    let (agent, machine) = match sandbox.lifecycle.runtime_image_origin {
        Some(layer2_core::sandbox::SandboxRuntimeImageOrigin::ManagedDesktop) => (image, None),
        Some(layer2_core::sandbox::SandboxRuntimeImageOrigin::ManagedMachine) => {
            (String::new(), Some(image))
        }
        _ => return None,
    };
    Some(layer3_adapter::ReleasedRuntime {
        revision: 0,
        agent,
        machine,
        lane_revisions: None,
    })
}

#[cfg(test)]
impl SandboxWorker {
    pub(in crate::sandbox) fn check_cold_bootstrap_credential_for_test(
        sandbox: &Sandbox,
        material: CredentialMaterial,
    ) -> Result<(), PhaseBError> {
        bootstrap_credential(sandbox, material).map(|_| ())
    }
}

impl SandboxWorker {
    /// Complete Phase B after the allocation and the issuer return their durable results.
    #[cfg(test)]
    pub(in crate::sandbox) async fn execute_cold_bootstrap(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        workspace: WorkspacePlan,
        material: CredentialMaterial,
    ) -> Result<
        (
            Sandbox,
            SandboxCredentialAuthority,
            BootstrapRuntimeResponse,
        ),
        PhaseBError,
    > {
        self.execute_cold_bootstrap_with_bound(store, ctx, workspace, material, None)
            .await
    }

    // formal: blocked — Retain the fresh binding or read the exact executing parent before bootstrap. | MongoDB, receiver and provider effects | provision_bootstrap_parent selects the original parent and carries the fresh binding observation. | sandbox::worker_tests::execution_tests::b2_mongo_contracts::cold_bootstrap_replays_one_claim_one_mint_one_install
    pub(in crate::sandbox) async fn execute_cold_bootstrap_with_bound(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        workspace: WorkspacePlan,
        material: CredentialMaterial,
        freshly_bound: Option<Sandbox>,
    ) -> Result<
        (
            Sandbox,
            SandboxCredentialAuthority,
            BootstrapRuntimeResponse,
        ),
        PhaseBError,
    > {
        let mut progress = ColdBootstrapAttempt {
            attempt: ctx.attempt,
            op_fence: ctx.lease.op_fence,
            stage: "operation_claim",
        };
        use ProvisionBootstrapParentAction as Action;
        use ProvisionBootstrapParentObservation as Observation;
        let mut observed = Observation::Entry(ctx.lease.op_kind, ctx.lease.phase, freshly_bound);
        let (current, freshly_bound) = loop {
            observed = match provision_bootstrap_parent(observed) {
                Action::ReadParent => {
                    progress.stage = "read_executing_create";
                    Observation::Read(
                        store
                            .read_executing_create(ctx)
                            .await
                            .map_err(|_| retry(ctx)),
                    )
                }
                Action::ReadRuntime(parent, fresh) => {
                    progress.stage = "read_executing_create";
                    let present = parent.runtime.is_some();
                    Observation::Runtime(parent, fresh, present)
                }
                Action::Run(parent, fresh) => break (parent, fresh),
                Action::RuntimeMissing => {
                    progress.stage = "runtime_missing";
                    return Err(retry(ctx));
                }
                Action::LoseCustody => return Err(PhaseBError::CustodyLost),
                Action::Refuse(error) => return Err(error),
            };
        };
        let authority = material.authority.clone();
        let response = self
            .bootstrap_initial_runtime(
                &current,
                ctx,
                workspace,
                material,
                freshly_bound,
                &mut progress,
            )
            .await?;
        progress.stage = "confirmed";
        Ok((current, authority, response))
    }

    /// Dispatch the owned Bootstrap only after admission, receiver binding and
    /// credential custody have been confirmed by the creation operation.
    // formal: blocked — Carry the original receiver, response and refusal through Bootstrap. | provider and Store effects | provision_bootstrap_send orders the fresh or adopted handle, confirmed send and exact receipt qualification. | sandbox::worker_tests::execution_tests::b2_mongo_contracts::cold_bootstrap_replays_one_claim_one_mint_one_install
    async fn bootstrap_initial_runtime(
        &self,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        workspace: WorkspacePlan,
        material: CredentialMaterial,
        freshly_bound: bool,
        progress: &mut ColdBootstrapAttempt,
    ) -> Result<BootstrapRuntimeResponse, PhaseBError> {
        progress.stage = "credential";
        let credential = bootstrap_credential(sandbox, material)?;
        progress.stage = "request";
        let request = cold_bootstrap_request(sandbox, ctx, credential, workspace)
            .map_err(|error| provider_failure(ctx, error))?;
        let adapter = self.dependencies.adapter.as_ref();
        use ProvisionBootstrapSendAction as Action;
        use ProvisionBootstrapSendObservation as Observation;
        let mut observed = Observation::Binding(freshly_bound, sandbox.runtime.as_ref());
        loop {
            observed = match provision_bootstrap_send(observed) {
                Action::Fresh(binding) => Observation::Handle(Ok(layer3_adapter::RuntimeHandle(
                    binding.runtime_id.clone(),
                ))),
                Action::Adopt => {
                    progress.stage = "adopt_runtime";
                    Observation::Handle(
                        crate::sandbox::runtime_attachment::adopt_bound_runtime(
                            adapter,
                            sandbox,
                            &self.config.deployment_id,
                        )
                        .await,
                    )
                }
                Action::ConfirmReceiver(handle) => {
                    let identity = &request
                        .provenance
                        .as_ref()
                        .ok_or(PhaseBError::Fatal)?
                        .runtime;
                    progress.stage = "confirm_receiver";
                    Observation::Reply(
                        with_confirmed_sandbox_receiver(
                            ctx,
                            &handle,
                            identity,
                            progress.authorized(adapter.bootstrap_runtime(&handle, &request)),
                        )
                        .await,
                    )
                }
                Action::ValidateReceipt(response) => {
                    progress.stage = "receipt";
                    let validated = require_cold_bootstrap_receipt(&request, &response);
                    Observation::Receipt(response, validated)
                }
                Action::Complete(response) => return Ok(response),
                Action::BindingMissing => return Err(PhaseBError::Fatal),
                Action::ReceiverMissing => return Err(progress.lost_receiver()),
                Action::ReceiverError(_) => {
                    progress.stage = "receiver_store";
                    return Err(retry(ctx));
                }
                Action::SendRefused(error) => {
                    progress.stage = match &error {
                        AdapterError::StaleFence { .. } => "bootstrap_stale_fence",
                        AdapterError::Unavailable(_) => "bootstrap_unavailable",
                        AdapterError::Rejected(_) => "bootstrap_refused",
                        _ => "bootstrap_error",
                    };
                    return Err(provider_failure(ctx, error));
                }
                Action::Refuse(error) => return Err(provider_failure(ctx, error)),
            };
        }
    }

    // formal: blocked — Preserve the initially admitted runtime release or reserve the original compatibility image. | Store release authority and admitted image projection | Release membership is checked by cma-sandbox-adapter release_uri_admitted. provision_release_selection reads the raw explicit image and original admitted agent before choosing the exact release or legacy reservation. | sandbox::worker::initial_runtime::tests::initial_runtime_release_preserves_admitted_agent_digest_after_release_advances
    pub(super) async fn initial_runtime_release(
        &self,
        sandbox: &Sandbox,
        spec: &layer3_adapter::SandboxSpec,
        generation: u64,
        purpose: InitialRuntimePurpose,
    ) -> Result<InitialRuntimeSelection, SandboxStoreError> {
        let (released, version) = self.config.release_for(spec);
        let admitted = match managed_desktop_creation_release(sandbox) {
            Some(admitted) => Some(admitted),
            None => {
                self.dependencies
                    .store
                    .admitted_runtime_release(sandbox)
                    .await?
            }
        };
        let explicit_image = spec.runtime_image.as_deref();
        let admitted = admitted.as_ref().map(|release| {
            let matched = explicit_image
                .filter(|image| !image.is_empty())
                .is_some_and(|image| release.image(image).is_some());
            (release, release.agent.as_str(), matched)
        });
        let selection = ProvisionReleaseSelection {
            admitted,
            has_lane_revisions: released
                .as_ref()
                .is_some_and(|release| release.lane_revisions.is_some()),
            configured: released.as_ref(),
            configured_version: &version,
            explicit_image,
            home_reservation: purpose == InitialRuntimePurpose::HomeReservation,
        };
        Ok(match provision_release_selection(selection) {
            ProvisionReleaseAction::Use(released, version) => {
                InitialRuntimeSelection::pinned(released.cloned(), version.to_owned())
            }
            ProvisionReleaseAction::CheckCurrent(released, version) => InitialRuntimeSelection {
                requires_current_release: true,
                released: Some(released.clone()),
                version: version.to_owned(),
            },
            ProvisionReleaseAction::ReserveLegacy => {
                // A legacy dispatch keeps its bootstrap image across restarts.
                let version = self
                    .dependencies
                    .store
                    .reserve_initial_runtime_image(
                        sandbox,
                        generation,
                        &self.config.runtime_version,
                    )
                    .await?;
                let release = layer3_adapter::ReleasedRuntime {
                    revision: 0,
                    agent: version.clone(),
                    machine: None,
                    lane_revisions: None,
                };
                InitialRuntimeSelection::pinned(Some(release), version)
            }
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum InitialRuntimePurpose {
    HomeReservation,
    Provision,
}

pub(super) struct InitialRuntimeSelection {
    pub(super) released: Option<layer3_adapter::ReleasedRuntime>,
    pub(super) version: String,
    pub(super) requires_current_release: bool,
}

impl InitialRuntimeSelection {
    fn pinned(released: Option<layer3_adapter::ReleasedRuntime>, version: String) -> Self {
        Self {
            released,
            version,
            requires_current_release: false,
        }
    }
}

#[cfg(test)]
#[path = "initial_runtime_tests.rs"]
mod tests;

#[cfg(test)]
use layer2_core::sandbox::{ProvisioningExecution, RuntimeBinding};
#[cfg(test)]
use layer3_adapter::SandboxAdapter;

#[cfg(test)]
impl SandboxWorker {
    pub(in crate::sandbox) async fn bootstrap_fixture_runtime(
        adapter: &dyn SandboxAdapter,
        parent: &mut Sandbox,
        material: CredentialMaterial,
        execution: ProvisioningExecution,
        at: String,
    ) -> RuntimeBinding {
        use layer2_core::WorkspaceId;
        use layer3_adapter::{RuntimeProvisionRequest, WorkspaceSource};
        let admitted_at_ms = layer2_core::seconds_from_rfc3339(&at).unwrap() as i64 * 1_000;
        let lease = layer2_core::sandbox::lifecycle::ActiveOpLease::successor(
            None,
            format!("create:{}", parent.id),
            MajorOpKind::ProvisionSandbox,
            "parent".into(),
            admitted_at_ms,
        )
        .unwrap();

        let spec = crate::sandbox::runtime_mapping::sandbox_spec(parent, "test").unwrap();
        let runtime_version = spec.runtime_image.clone().unwrap_or_else(|| {
            layer3_adapter::codex::CodexSandboxSpec::default()
                .deployment
                .image
                .uri
        });
        let home_identity = spec.home_volume.as_ref().unwrap().identity().unwrap();
        let handle = adapter
            .provision_runtime(&RuntimeProvisionRequest::new(1, spec))
            .await
            .unwrap();
        let boot_id = adapter.runtime_status(&handle).await.unwrap().boot_id;
        let rt_op_id = lease
            .effect_keys(parent.id.as_str())
            .supervisor_operation_key("bootstrap-runtime")
            .to_string();
        let request = BootstrapRuntimeRequest::new_v4(
            lease.op_fence,
            BootstrapRuntimePayload {
                rt_op_id,
                credential: CredentialPlan {
                    value: RuntimeCredential::new(material.value.expose()),
                    custody_generation: Some(material.authority.generation),
                    github_route: material.github_route,
                },
                install: CommandPlan {
                    commands: parent.profile.content.software_install_commands.clone(),
                    timeout_seconds: execution.command_timeout_seconds,
                    total_timeout_seconds: execution.total_timeout_seconds,
                    output_limit_bytes: layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
                },
                default_workspace: WorkspacePlan {
                    workspace_id: WorkspaceId::generate().to_string(),
                    name: "bootstrap-seed".into(),
                    source: WorkspaceSource::Init,
                    clone_depth: execution.clone_depth,
                    repository_connection_id: None,
                },
            },
            MutationProvenance {
                originating_fence: lease.originating_fence(),
                runtime: RuntimeIdentity {
                    sandbox_id: parent.id.to_string(),
                    generation: 1,
                    home_identity,
                    boot_id: boot_id.clone(),
                },
                workspace_id: None,
            },
        );
        adapter.bootstrap_runtime(&handle, &request).await.unwrap();
        parent.hydrate_operation_lease(Some(lease));
        RuntimeBinding {
            boot_id: Some(boot_id),
            runtime_id: handle.0,
            runtime_version,
            provision_generation: Some(1),
            bound_at: at,
        }
    }
}
