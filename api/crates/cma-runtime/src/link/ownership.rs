use crate::{failure::RuntimeError, supervisor::Supervisor};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use cma_runtime_wire::owner_protocol::{
    OwnerConfirmation, SandboxOwnerAcknowledgement, SandboxOwnerChallenge,
    SandboxOwnerConfirmation, SandboxOwnerWatermark, SandboxTransportOwner, TransportOwner,
    SANDBOX_OWNER_CHALLENGE_PATH, SANDBOX_OWNER_CONFIRM_PATH, SANDBOX_OWNER_HEADER,
    SANDBOX_OWNER_REVOKE_PATH, SANDBOX_OWNER_WATERMARK_PATH,
};
use cma_runtime_wire::wire::v4::{MutationProvenance, RuntimeIdentity};
use cma_runtime_wire::wire::{RequestFrame, ResponseFrame};
use std::sync::Arc;

fn require_agent(agent: &str, owner: &TransportOwner) -> Result<(), RuntimeError> {
    if owner.agent_id != agent {
        return Err(RuntimeError::rejected(
            "manager_ownership_identity",
            "ownership token names another Agent",
        ));
    }
    owner.validate().map_err(|_| {
        RuntimeError::rejected("manager_ownership_invalid", "ownership token is invalid")
    })
}

pub(super) async fn dispatch(
    supervisor: &Supervisor,
    request: RequestFrame,
    owner: Option<TransportOwner>,
) -> ResponseFrame {
    let operation = request.operation();
    let target = cma_runtime_wire::wire::agent_target(&request)
        .map(str::to_owned)
        .or_else(|| owner.as_ref().map(|owner| owner.agent_id.clone()));
    let Some(target) = target else {
        return supervisor.dispatch(request).await;
    };
    let session = match supervisor.manager_ownership.session(&target, owner).await {
        Ok(session) => session,
        Err(error) => return error.response(operation),
    };
    let permit = match session.permit().await {
        Ok(permit) => permit,
        Err(error) => return error.response(operation),
    };
    let response = supervisor.dispatch(request).await;
    drop(permit);
    if session.permit().await.is_err() {
        RuntimeError::rejected(
            "manager_ownership_stale",
            "transport ownership expired during control execution",
        )
        .response(operation)
    } else {
        response
    }
}

pub(super) async fn challenge(
    Path(agent): Path<String>,
    State(supervisor): State<Arc<Supervisor>>,
    Json(owner): Json<TransportOwner>,
) -> Response {
    if let Err(error) = require_agent(&agent, &owner) {
        return super::runtime_failure(error);
    }
    match supervisor.manager_ownership.challenge(owner).await {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => super::runtime_failure(error),
    }
}

pub(super) async fn confirm(
    Path(agent): Path<String>,
    State(supervisor): State<Arc<Supervisor>>,
    Json(request): Json<OwnerConfirmation>,
) -> Response {
    if let Err(error) = require_agent(&agent, &request.owner) {
        return super::runtime_failure(error);
    }
    match supervisor.manager_ownership.confirm(request).await {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => super::runtime_failure(error),
    }
}

pub(super) async fn revoke(
    Path(agent): Path<String>,
    State(supervisor): State<Arc<Supervisor>>,
    Json(owner): Json<TransportOwner>,
) -> Response {
    if let Err(error) = require_agent(&agent, &owner) {
        return super::runtime_failure(error);
    }
    match supervisor.manager_ownership.revoke(owner).await {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => super::runtime_failure(error),
    }
}

pub(super) fn sandbox_routes() -> Router<Arc<Supervisor>> {
    Router::new()
        .route(SANDBOX_OWNER_WATERMARK_PATH, post(sandbox_watermark))
        .route(SANDBOX_OWNER_CHALLENGE_PATH, post(challenge_sandbox))
        .route(SANDBOX_OWNER_CONFIRM_PATH, post(confirm_sandbox))
        .route(SANDBOX_OWNER_REVOKE_PATH, post(revoke_sandbox))
}

async fn sandbox_watermark(
    State(supervisor): State<Arc<Supervisor>>,
    Json(receiver): Json<RuntimeIdentity>,
) -> Result<Json<SandboxOwnerWatermark>, Response> {
    supervisor
        .verify_mutation_runtime(&receiver)
        .map_err(super::runtime_failure)?;
    supervisor
        .manager_ownership
        .sandbox_watermark(&receiver)
        .await
        .map(Json)
        .map_err(super::runtime_failure)
}

async fn challenge_sandbox(
    State(supervisor): State<Arc<Supervisor>>,
    Json(owner): Json<SandboxTransportOwner>,
) -> Result<Json<SandboxOwnerChallenge>, Response> {
    supervisor
        .verify_mutation_runtime(&owner.runtime)
        .map_err(super::runtime_failure)?;
    supervisor
        .manager_ownership
        .challenge_sandbox(owner)
        .await
        .map(Json)
        .map_err(super::runtime_failure)
}

async fn confirm_sandbox(
    State(supervisor): State<Arc<Supervisor>>,
    Json(request): Json<SandboxOwnerConfirmation>,
) -> Result<Json<SandboxOwnerAcknowledgement>, Response> {
    supervisor
        .verify_mutation_runtime(&request.owner.runtime)
        .map_err(super::runtime_failure)?;
    supervisor
        .manager_ownership
        .confirm_sandbox(request)
        .await
        .map(Json)
        .map_err(super::runtime_failure)
}

async fn revoke_sandbox(
    State(supervisor): State<Arc<Supervisor>>,
    Json(owner): Json<SandboxTransportOwner>,
) -> Result<Json<SandboxOwnerAcknowledgement>, Response> {
    supervisor
        .verify_mutation_runtime(&owner.runtime)
        .map_err(super::runtime_failure)?;
    supervisor
        .manager_ownership
        .revoke_sandbox(owner)
        .await
        .map(Json)
        .map_err(super::runtime_failure)
}

pub(super) enum MutationOwner {
    Agent(String, Option<TransportOwner>),
    Sandbox(String, Option<SandboxTransportOwner>),
    PreparedSlot {
        slot: String,
        sandbox: String,
        owner: Option<SandboxTransportOwner>,
    },
}

impl MutationOwner {
    pub(super) fn from_headers(
        headers: &HeaderMap,
        provenance: &MutationProvenance,
        slot: Option<String>,
        sandbox_owner_for_slot: bool,
    ) -> Result<Self, RuntimeError> {
        let agent = super::conversation::ownership_header(headers)?;
        let mut values = headers.get_all(SANDBOX_OWNER_HEADER).iter();
        let sandbox = values
            .next()
            .map(|value| {
                let invalid = || {
                    RuntimeError::rejected(
                        "manager_ownership_invalid",
                        "invalid Sandbox ownership header",
                    )
                };
                if values.next().is_some() {
                    return Err(invalid());
                }
                SandboxTransportOwner::from_header(value.to_str().map_err(|_| invalid())?)
                    .map_err(|_| invalid())
            })
            .transpose()?;
        let sandbox_id = &provenance.runtime.sandbox_id;
        if sandbox
            .as_ref()
            .is_some_and(|owner| owner.runtime != provenance.runtime)
        {
            return Err(invalid_target());
        }
        match (slot, agent, sandbox) {
            (Some(slot), None, owner) if sandbox_owner_for_slot => Ok(Self::PreparedSlot {
                slot,
                sandbox: sandbox_id.clone(),
                owner,
            }),
            (Some(slot), agent, None) => Ok(Self::Agent(slot, agent)),
            (None, None, owner) if provenance.workspace_id.is_none() => {
                Ok(Self::Sandbox(sandbox_id.clone(), owner))
            }
            _ => Err(invalid_target()),
        }
    }

    pub(super) async fn session(
        self,
        supervisor: &Supervisor,
    ) -> Result<crate::manager_ownership::OwnerSession, RuntimeError> {
        match self {
            Self::Agent(slot, owner) => supervisor.manager_ownership.session(&slot, owner).await,
            Self::Sandbox(id, owner)
            | Self::PreparedSlot {
                sandbox: id, owner, ..
            } => {
                supervisor
                    .manager_ownership
                    .sandbox_session(&id, owner)
                    .await
            }
        }
    }
}

pub(super) enum MutationTarget {
    Sandbox,
    Credential,
    Workspace(String, String),
    Slot(String, Option<cma_runtime_wire::wire::v4::WorktreeTarget>),
    Reopen(String, String),
}

pub(super) struct ResolvedMutationTarget {
    pub(super) scope: crate::mutation_ledger::MutationScope,
    pub(super) slot: Option<String>,
    pub(super) workspace: Option<String>,
    pub(super) worktree: Option<String>,
}

impl MutationTarget {
    pub(super) fn resolve(
        self,
        supervisor: &Supervisor,
        provenance: &cma_runtime_wire::wire::v4::MutationProvenance,
    ) -> crate::failure::Result<ResolvedMutationTarget> {
        use crate::mutation_ledger::MutationScope;

        let unscoped = |scope| ResolvedMutationTarget {
            scope,
            slot: None,
            workspace: None,
            worktree: None,
        };
        let (slot, worktree) = match self {
            Self::Sandbox => return Ok(unscoped(MutationScope::Sandbox)),
            Self::Credential => return Ok(unscoped(MutationScope::Credential)),
            Self::Workspace(workspace, name) => {
                return Ok(ResolvedMutationTarget {
                    scope: MutationScope::Workspace { workspace },
                    slot: None,
                    workspace: Some(name),
                    worktree: None,
                })
            }
            Self::Slot(slot, worktree) => (slot, worktree),
            Self::Reopen(slot, cwd) => (slot, Some(supervisor.mutation_worktree(&cwd)?)),
        };
        crate::paths::safe_component(&slot, "agent slot")?;
        let workspace = provenance.workspace_id.clone().ok_or_else(invalid_target)?;
        let (name, worktree) = worktree
            .map(|target| (target.workspace, target.name))
            .unzip();
        Ok(ResolvedMutationTarget {
            scope: MutationScope::AgentSlot {
                workspace,
                slot: slot.clone(),
            },
            slot: Some(slot),
            workspace: name,
            worktree,
        })
    }
}

pub(super) fn invalid_target() -> RuntimeError {
    RuntimeError::rejected(
        "runtime_mutation_identity",
        "mutation requires its exact runtime and resource identity",
    )
}

#[cfg(test)]
#[path = "sandbox_tests.rs"]
mod sandbox_tests;

#[cfg(test)]
pub(super) mod tests {
    use crate::link::conversation::tests::{acknowledge_prefix, next, ready, ClientSocket};
    use crate::link::v4_tests::{owner, Fixture};
    use cma_runtime_wire::owner_protocol::{TransportOwner, OWNER_HEADER};
    use cma_runtime_wire::wire::v4::OpenAgentCompleteReceipt;
    use cma_runtime_wire::ConversationId;
    use serde_json::Value;
    use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Error};

    pub(in crate::link) async fn connect(
        fixture: &Fixture,
        boot: &str,
        operation: &str,
        conversation: &ConversationId,
        stream: Option<&str>,
        owner: &TransportOwner,
    ) -> Result<ClientSocket, Error> {
        let mut url = reqwest::Url::parse(&format!(
            "ws://{}/runtime/agents/{}/conversation",
            fixture.address, owner.agent_id
        ))
        .unwrap();
        url.query_pairs_mut().append_pair("outputAck", "1");
        if !boot.is_empty() {
            url.query_pairs_mut()
                .append_pair("bootId", boot)
                .append_pair("rtOpId", operation)
                .append_pair("conversationId", &conversation.0);
        }
        if let Some(stream) = stream {
            url.query_pairs_mut().append_pair("streamId", stream);
        }
        let mut request = url.as_str().into_client_request().unwrap();
        request
            .headers_mut()
            .insert("x-cma-runtime-token", fixture.token.parse().unwrap());
        request
            .headers_mut()
            .insert(OWNER_HEADER, owner.header().unwrap().parse().unwrap());
        tokio_tungstenite::connect_async(request)
            .await
            .map(|(socket, _)| socket)
    }

    pub(in crate::link) async fn assert_receipt_bound_attachment(
        fixture: &Fixture,
        receipt: &OpenAgentCompleteReceipt,
    ) {
        let first = owner(1);
        fixture.confirm(&first).await;
        let boot = fixture.runtime.boot_id.as_str();
        let operation = receipt.rt_op_id.as_str();
        let conversation = &receipt.conversation_id;
        for (boot, operation, stream) in [
            ("", "", None),
            ("another-boot", operation, None),
            (boot, "another-operation", None),
            (
                boot,
                operation,
                Some("00000000-0000-0000-0000-000000000000"),
            ),
        ] {
            let Error::Http(response) =
                connect(fixture, boot, operation, conversation, stream, &first)
                    .await
                    .unwrap_err()
            else {
                panic!("attachment must be refused before the upgrade");
            };
            assert_eq!(response.status().as_u16(), 409);
            let body: Value = serde_json::from_slice(response.body().as_deref().unwrap()).unwrap();
            assert_eq!(body["code"], "output_reattachment_refused");
        }
        let mut socket = connect(fixture, boot, operation, conversation, None, &first)
            .await
            .unwrap();
        let initial = ready(&mut socket).await;
        let stream = initial["outputAcknowledgement"]["streamId"]
            .as_str()
            .unwrap();
        assert_eq!(
            initial["reattachedOutput"]["boundary"]["acknowledged_through"],
            0
        );
        let (digest, terminal) =
            acknowledge_prefix(&mut socket, stream.parse().unwrap(), conversation).await;
        socket.close(None).await.unwrap();
        let successor = owner(2);
        fixture.confirm(&successor).await;
        assert!(matches!(
            connect(fixture, boot, operation, conversation, None, &first).await,
            Err(Error::Http(response)) if response.status().as_u16() == 400
        ));
        assert!(matches!(
            connect(fixture, boot, operation, conversation, None, &successor).await,
            Err(Error::Http(response)) if response.status().as_u16() == 409
        ));
        let mut socket = connect(
            fixture,
            boot,
            operation,
            conversation,
            Some(stream),
            &successor,
        )
        .await
        .unwrap();
        let resumed = ready(&mut socket).await;
        let output = &resumed["reattachedOutput"];
        assert_eq!(output["boundary"]["acknowledged_through"], 1);
        assert_eq!(output["boundary"]["stream_id"], stream);
        assert_eq!(output["acknowledgedPayloadSha256"], digest);
        assert_eq!(next(&mut socket).await, terminal);
        socket.close(None).await.unwrap();
    }
}
