use super::*;
use crate::link::v4_tests::Fixture;
use crate::test_http_response_shared::{assert_status, checked_json};
use reqwest::StatusCode;
use serde_json::Value;

use cma_runtime_wire::wire::v4::{
    BootstrapPreparedRuntimeResponse, BOOTSTRAP_PREPARED_RUNTIME_PATH,
};

async fn prepared(
    fixture: &Fixture,
    owner: Option<&SandboxTransportOwner>,
    fence: u64,
) -> reqwest::Response {
    let request = reqwest::Client::new().post(format!("http://{}{BOOTSTRAP_PREPARED_RUNTIME_PATH}", fixture.address))
        .header("x-cma-runtime-token", &fixture.token)
        .json(&fixture.envelope(fence, 1, false, serde_json::json!({
            "rt_op_id": "a".repeat(64),
            "install": {"commands": [], "timeout_s": 1, "total_timeout_s": 2, "output_limit": 1024}
        })));
    match owner {
        Some(owner) => request.header(SANDBOX_OWNER_HEADER, owner.header().unwrap()),
        None => request,
    }
    .send()
    .await
    .unwrap()
}

#[tokio::test]
async fn sandbox_ownership_takeover_fences_slotless_receipts_after_restart() {
    let mut fixture = Fixture::new().await;
    let mut owner = SandboxTransportOwner {
        protocol: cma_runtime_wire::owner_protocol::OWNER_PROTOCOL_VERSION,
        runtime: fixture.runtime.clone(),
        instance_id: "member-one".into(),
        epoch: 4,
    };
    let original: BootstrapPreparedRuntimeResponse = fixture
        .with_sandbox_renewals(&owner, async {
            checked_json(prepared(&fixture, Some(&owner), 1).await, StatusCode::OK).await
        })
        .await;

    fixture.restart().await;
    assert_ne!(owner.runtime.boot_id, fixture.runtime.boot_id);
    let response = prepared(&fixture, None, 2).await;
    let response: Value = checked_json(response, StatusCode::BAD_REQUEST).await;
    assert_eq!(response["code"], "manager_ownership_stale");
    owner.runtime = fixture.runtime.clone();
    assert_status(
        fixture
            .post(SANDBOX_OWNER_CHALLENGE_PATH, &owner, None)
            .await,
        StatusCode::BAD_REQUEST,
    )
    .await;
    let successor = SandboxTransportOwner {
        instance_id: "member-two".into(),
        epoch: 5,
        ..owner.clone()
    };
    let replay: BootstrapPreparedRuntimeResponse = fixture
        .with_sandbox_renewals(&successor, async {
            let refused: Value = checked_json(
                prepared(&fixture, Some(&owner), 2).await,
                StatusCode::BAD_REQUEST,
            )
            .await;
            assert_eq!(refused["code"], "manager_ownership_stale", "{refused}");
            checked_json(
                prepared(&fixture, Some(&successor), 2).await,
                StatusCode::OK,
            )
            .await
        })
        .await;
    assert_eq!(replay.authority_fence, 2);
    assert_eq!(replay.receipt, original.receipt);
}

#[tokio::test]
async fn sandbox_watermark_authenticates_and_reads_the_durable_home_across_boots() {
    use cma_runtime_wire::owner_protocol::{
        SandboxOwnerRecord, SandboxOwnerWatermark, SANDBOX_OWNER_WATERMARK_PATH,
    };

    let mut fixture = Fixture::new().await;
    let unauthorized = reqwest::Client::new()
        .post(format!(
            "http://{}{SANDBOX_OWNER_WATERMARK_PATH}",
            fixture.address
        ))
        .json(&fixture.runtime)
        .send()
        .await
        .unwrap();
    assert_status(unauthorized, StatusCode::UNAUTHORIZED).await;

    let absent = fixture
        .post(SANDBOX_OWNER_WATERMARK_PATH, &fixture.runtime, None)
        .await;
    assert_eq!(
        checked_json::<SandboxOwnerWatermark>(absent, StatusCode::OK).await,
        SandboxOwnerWatermark {
            receiver: fixture.runtime.clone(),
            record: SandboxOwnerRecord::Absent,
        }
    );
    let owner = SandboxTransportOwner {
        protocol: cma_runtime_wire::owner_protocol::OWNER_PROTOCOL_VERSION,
        runtime: fixture.runtime.clone(),
        instance_id: "fixture-member".into(),
        epoch: 4,
    };
    fixture
        .with_sandbox_renewals(&owner, std::future::ready(()))
        .await;
    fixture.restart().await;
    let refused = fixture
        .post(SANDBOX_OWNER_WATERMARK_PATH, &owner.runtime, None)
        .await;
    assert_status(refused, StatusCode::BAD_REQUEST).await;
    let present = fixture
        .post(SANDBOX_OWNER_WATERMARK_PATH, &fixture.runtime, None)
        .await;
    assert_eq!(
        checked_json::<SandboxOwnerWatermark>(present, StatusCode::OK).await,
        SandboxOwnerWatermark {
            receiver: fixture.runtime.clone(),
            record: SandboxOwnerRecord::Present {
                owner,
                retired: false
            },
        }
    );
}
