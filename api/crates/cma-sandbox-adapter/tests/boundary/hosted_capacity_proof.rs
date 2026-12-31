use cma_runtime_wire::{
    agent_capacity_recovery::{
        CapacityRecoveryConfirmation, CapacityRecoveryError as Error, CapacityRecoveryNativeProof,
        CapacityRecoveryRequest, ConfirmedAgentState, RetainedAgentTarget, RetainedOutputBoundary,
    },
    runtime::RuntimeHandle,
};
use cma_sandbox_adapter::{
    provider_capacity_policy::{
        body_chunk_fits, declared_body_fits, native_recycle_proof, use_native_capacity_transport,
        PROOF_BYTES,
    },
    provider_capacity_proof::{read_provider_proof, require_success},
};
use reqwest::{Body, Response, StatusCode};

#[test]
fn capacity_proof_bounds_and_status_preserve_exact_limits() {
    for status in [200, 204, 299] {
        assert_eq!(
            require_success(StatusCode::from_u16(status).unwrap()),
            Ok(())
        );
    }
    for (status, expected) in [
        (199, Error::Unavailable),
        (300, Error::Unavailable),
        (399, Error::Unavailable),
        (400, Error::IdentityConflict),
        (401, Error::Unavailable),
        (403, Error::Unavailable),
        (404, Error::Unsupported),
        (405, Error::Unavailable),
        (408, Error::Unavailable),
        (409, Error::IdentityConflict),
        (410, Error::Unavailable),
        (500, Error::Unavailable),
        (501, Error::Unsupported),
        (502, Error::Unavailable),
    ] {
        assert_eq!(
            require_success(StatusCode::from_u16(status).unwrap()),
            Err(expected)
        );
    }
    assert_eq!(PROOF_BYTES, 262_144);
    assert!(declared_body_fits(None));
    assert!(declared_body_fits(Some(262_144)));
    assert!(!declared_body_fits(Some(262_145)));
    assert!(body_chunk_fits(262_143, 1));
    assert!(body_chunk_fits(262_144, 0));
    assert!(!body_chunk_fits(262_144, 1));
    assert!(!body_chunk_fits(usize::MAX, 1));
}

#[test]
fn native_capacity_transport_and_recycle_follow_the_original_evidence() {
    assert!(use_native_capacity_transport(Some(&"bound endpoint")));
    assert!(!use_native_capacity_transport(None::<&&str>));
    assert_eq!(
        native_recycle_proof(11, Ok("original proof")),
        Ok((11, "original proof"))
    );
    assert_eq!(
        native_recycle_proof(11, Err::<&str, _>(Error::StateUnconfirmed)),
        Err(Error::StateUnconfirmed)
    );
}

fn confirmed_proof() -> CapacityRecoveryNativeProof {
    CapacityRecoveryNativeProof {
        cwd: "/workspace".into(),
        confirmation: CapacityRecoveryConfirmation {
            request: CapacityRecoveryRequest {
                operation_key: "capacity-recovery:fixture".into(),
                writer_fence: 7,
                challenge: "f".repeat(32),
                target: RetainedAgentTarget {
                    sandbox_id: "sandbox".into(),
                    agent_id: "agent".into(),
                    runtime: RuntimeHandle::new("retained-runtime"),
                    boot_id: "b".repeat(32),
                    provision_generation: 9,
                    home_identity: "h".repeat(43),
                    conversation_id: "retained-native".into(),
                    conversation_generation: 2,
                    original_open_operation: "agent:agent:open:v1".into(),
                    original_open_sha256: "c".repeat(64),
                    active_turn: None,
                },
            },
            native_state: ConfirmedAgentState::Idle,
            output: RetainedOutputBoundary {
                stream_id: "retained-output".into(),
                acknowledged_through: 12,
                first_retained: 13,
                observed_through: 15,
            },
        },
    }
}

fn response(status: u16, body: impl Into<Body>) -> Response {
    http::Response::builder()
        .status(status)
        .body(body.into())
        .unwrap()
        .into()
}

#[tokio::test]
async fn provider_http_proof_keeps_status_size_and_confirmation_order() {
    let proof = confirmed_proof();
    let request = &proof.confirmation.request;
    let encoded = serde_json::to_vec(&proof).unwrap();
    let mut at_limit = encoded.clone();
    at_limit.resize(262_144, b' ');
    assert_eq!(
        read_provider_proof(response(200, at_limit.clone()), request).await,
        Ok(proof.clone())
    );
    let mut oversized = at_limit.clone();
    oversized.push(b' ');
    assert_eq!(
        read_provider_proof(response(404, oversized.clone()), request).await,
        Err(Error::Unsupported)
    );
    assert_eq!(
        read_provider_proof(response(200, oversized), request).await,
        Err(Error::StateUnconfirmed)
    );

    // Unknown length takes the streaming limit. The body is valid JSON even
    // with one additional space, so decoding alone would accept both.
    for (extra, expected) in [
        (vec![], Ok(proof.clone())),
        (vec![b' '], Err(Error::StateUnconfirmed)),
    ] {
        let chunks = [at_limit.clone(), extra].map(Ok::<_, std::io::Error>);
        let streamed = response(200, Body::wrap_stream(futures_util::stream::iter(chunks)));
        assert_eq!(streamed.content_length(), None);
        assert_eq!(read_provider_proof(streamed, request).await, expected);
    }
    assert_eq!(
        read_provider_proof(response(200, "not JSON"), request).await,
        Err(Error::StateUnconfirmed)
    );
    let mut foreign = proof.clone();
    foreign.confirmation.request.challenge = "e".repeat(32);
    assert_eq!(
        read_provider_proof(
            response(200, serde_json::to_vec(&foreign).unwrap()),
            request
        )
        .await,
        Err(Error::StateUnconfirmed)
    );
}
