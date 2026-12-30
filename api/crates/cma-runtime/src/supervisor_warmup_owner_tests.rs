use super::*;

use crate::supervisor::Supervisor;
use axum::http::HeaderMap;
use cma_runtime_wire::owner_protocol::{
    OwnerAcknowledgement, OwnerChallenge, OwnerConfirmation, SandboxOwnerAcknowledgement,
    SandboxOwnerChallenge, SandboxOwnerConfirmation, SandboxTransportOwner, TransportOwner,
    OWNER_HEADER, OWNER_PROTOCOL_VERSION, SANDBOX_OWNER_CHALLENGE_PATH, SANDBOX_OWNER_CONFIRM_PATH,
    SANDBOX_OWNER_HEADER,
};

async fn confirm_sandbox(supervisor: &Arc<Supervisor>, owner: &SandboxTransportOwner) {
    let challenge: SandboxOwnerChallenge =
        receipt(supervisor, SANDBOX_OWNER_CHALLENGE_PATH, owner).await;
    assert_eq!(&challenge.owner, owner);
    let acknowledgement: SandboxOwnerAcknowledgement = receipt(
        supervisor,
        SANDBOX_OWNER_CONFIRM_PATH,
        &SandboxOwnerConfirmation {
            owner: challenge.owner,
            nonce: challenge.nonce,
        },
    )
    .await;
    assert_eq!(&acknowledgement.owner, owner);
}

pub(super) fn sandbox_headers(owner: &SandboxTransportOwner) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        SANDBOX_OWNER_HEADER,
        owner.header().unwrap().parse().unwrap(),
    );
    headers
}

pub(super) fn agent_headers(owner: &TransportOwner) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(OWNER_HEADER, owner.header().unwrap().parse().unwrap());
    headers
}

pub(super) async fn adopt_with_sandbox_ownership(
    supervisor: &Arc<Supervisor>,
    open: &OpenAgentCompleteRequest,
    mut adopt: PrepareAgentResourcesRequest,
) -> (
    PrepareAgentResourcesResponse,
    SandboxTransportOwner,
    TransportOwner,
) {
    let route = "/runtime/control";
    let initial_owner = SandboxTransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        runtime: adopt.provenance.as_ref().unwrap().runtime.clone(),
        instance_id: "fixture-manager".into(),
        epoch: 4,
    };
    confirm_sandbox(supervisor, &initial_owner).await;

    let stale = SandboxTransportOwner {
        epoch: 3,
        ..initial_owner.clone()
    };
    let mut foreign = initial_owner.clone();
    foreign.runtime.generation += 1;
    let mut both = sandbox_headers(&initial_owner);
    let agent_owner = TransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        agent_id: adopt.request.resources.agent_id.as_str().to_owned(),
        instance_id: "agent-manager".into(),
        epoch: 1,
    };
    both.insert(OWNER_HEADER, agent_owner.header().unwrap().parse().unwrap());
    let mut higher_fence = adopt.clone();
    higher_fence.authority_fence = 50;
    let higher_fence = ControlRequest::PrepareAgentResources(Box::new(higher_fence));
    for (headers, code) in [
        (HeaderMap::new(), "manager_ownership_stale"),
        (sandbox_headers(&stale), "manager_ownership_stale"),
        (sandbox_headers(&foreign), "runtime_mutation_identity"),
        (both, "runtime_mutation_identity"),
    ] {
        let (status, body) = post_with_headers(supervisor, route, &higher_fence, headers).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["code"],
            code
        );
    }
    let (status, body) = post_with_headers(
        supervisor,
        OPEN_AGENT_COMPLETE_PATH,
        open,
        sandbox_headers(&initial_owner),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()["code"],
        "runtime_mutation_identity"
    );

    let (status, body) = post_with_headers(
        supervisor,
        route,
        &ControlRequest::PrepareAgentResources(Box::new(adopt.clone())),
        sandbox_headers(&initial_owner),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let ControlResponse::PrepareAgentResources(adopted) = serde_json::from_slice(&body).unwrap()
    else {
        panic!("expected prepared adoption receipt");
    };
    assert_eq!(adopted.authority_fence, 5);

    let successor = SandboxTransportOwner {
        epoch: 5,
        instance_id: "successor-manager".into(),
        ..initial_owner.clone()
    };
    confirm_sandbox(supervisor, &successor).await;
    let (status, body) = post_with_headers(
        supervisor,
        route,
        &higher_fence,
        sandbox_headers(&initial_owner),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()["code"],
        "manager_ownership_stale"
    );
    adopt.authority_fence = 6;
    let (status, body) = post_with_headers(
        supervisor,
        route,
        &ControlRequest::PrepareAgentResources(Box::new(adopt.clone())),
        sandbox_headers(&successor),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let ControlResponse::PrepareAgentResources(replay) = serde_json::from_slice(&body).unwrap()
    else {
        panic!("expected replay of the prepared adoption receipt");
    };
    assert_eq!(replay.authority_fence, 6);
    assert_eq!(replay.receipt, adopted.receipt);
    let owner_path = format!("/runtime/agents/{}/manager-ownership", agent_owner.agent_id);
    let challenge: OwnerChallenge =
        receipt(supervisor, &format!("{owner_path}/challenge"), &agent_owner).await;
    let acknowledgement: OwnerAcknowledgement = receipt(
        supervisor,
        &format!("{owner_path}/confirm"),
        &OwnerConfirmation {
            owner: agent_owner.clone(),
            nonce: challenge.nonce,
        },
    )
    .await;
    assert_eq!(acknowledgement.owner, agent_owner);

    let installed = Some(adopt.request.credential.value.clone());
    assert_eq!(supervisor.credential.current().await, installed);
    let mut fresh = adopt.clone();
    fresh.authority_fence = 50;
    fresh.provenance.as_mut().unwrap().originating_fence = 50;
    fresh.request.rt_op_id = format!("{:064x}", 106);
    fresh.request.credential.value =
        cma_runtime_wire::runtime::RuntimeCredential::new("fixture-successor");
    fresh.request.credential.custody_generation = Some(3);
    for request in [
        higher_fence,
        ControlRequest::PrepareAgentResources(Box::new(fresh)),
    ] {
        let (status, body) =
            post_with_headers(supervisor, route, &request, sandbox_headers(&successor)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["code"],
            "manager_ownership_stale"
        );
    }
    assert_eq!(supervisor.credential.current().await, installed);
    adopt.authority_fence = 7;
    let (status, body) = post_with_headers(
        supervisor,
        route,
        &ControlRequest::PrepareAgentResources(Box::new(adopt)),
        agent_headers(&agent_owner),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let ControlResponse::PrepareAgentResources(agent_replay) =
        serde_json::from_slice(&body).unwrap()
    else {
        panic!("expected the Agent owner to replay its slot receipt");
    };
    assert_eq!(agent_replay.authority_fence, 7);
    assert_eq!(agent_replay.receipt, adopted.receipt);
    (adopted, successor, agent_owner)
}
