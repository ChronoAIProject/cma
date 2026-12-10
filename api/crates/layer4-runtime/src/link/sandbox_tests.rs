use super::*;
use crate::link::v4_tests::Fixture;
use serde_json::Value;

use layer3_adapter::wire::v4::{BootstrapPreparedRuntimeResponse, BOOTSTRAP_PREPARED_RUNTIME_PATH};

async fn confirm_sandbox(fixture: &Fixture, owner: &SandboxTransportOwner) {
    let challenge = fixture
        .post(SANDBOX_OWNER_CHALLENGE_PATH, owner, None)
        .await;
    assert_eq!(challenge.status(), 200);
    let challenge: SandboxOwnerChallenge = challenge.json().await.unwrap();
    assert_eq!(&challenge.owner, owner);
    let response = fixture
        .post(
            SANDBOX_OWNER_CONFIRM_PATH,
            &SandboxOwnerConfirmation {
                owner: challenge.owner,
                nonce: challenge.nonce,
            },
            None,
        )
        .await;
    assert_eq!(response.status(), 200);
    assert_eq!(
        &response
            .json::<SandboxOwnerAcknowledgement>()
            .await
            .unwrap()
            .owner,
        owner
    );
}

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
        protocol: layer3_adapter::owner_protocol::OWNER_PROTOCOL_VERSION,
        runtime: fixture.runtime.clone(),
        instance_id: "member-one".into(),
        epoch: 4,
    };
    let refused = prepared(&fixture, Some(&owner), 1).await;
    assert_eq!(refused.status(), 400);
    assert_eq!(
        refused.json::<Value>().await.unwrap()["code"],
        "manager_ownership_stale"
    );
    confirm_sandbox(&fixture, &owner).await;
    let response = prepared(&fixture, Some(&owner), 1).await;
    assert_eq!(response.status(), 200);
    let original: BootstrapPreparedRuntimeResponse = response.json().await.unwrap();

    fixture.restart().await;
    assert_ne!(owner.runtime.boot_id, fixture.runtime.boot_id);
    let response = prepared(&fixture, None, 2).await;
    assert_eq!(response.status(), 400);
    assert_eq!(
        response.json::<Value>().await.unwrap()["code"],
        "manager_ownership_stale"
    );
    owner.runtime = fixture.runtime.clone();
    assert_eq!(
        fixture
            .post(SANDBOX_OWNER_CHALLENGE_PATH, &owner, None)
            .await
            .status(),
        400
    );
    let successor = SandboxTransportOwner {
        instance_id: "member-two".into(),
        epoch: 5,
        ..owner.clone()
    };
    confirm_sandbox(&fixture, &successor).await;
    let refused = prepared(&fixture, Some(&owner), 2).await;
    assert_eq!(refused.status(), 400);
    assert_eq!(
        refused.json::<Value>().await.unwrap()["code"],
        "manager_ownership_stale"
    );
    let response = prepared(&fixture, Some(&successor), 2).await;
    assert_eq!(response.status(), 200);
    let replay: BootstrapPreparedRuntimeResponse = response.json().await.unwrap();
    assert_eq!(replay.authority_fence, 2);
    assert_eq!(replay.receipt, original.receipt);
}

#[tokio::test]
async fn sandbox_watermark_authenticates_and_reads_the_durable_home_across_boots() {
    use layer3_adapter::owner_protocol::{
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
    assert_eq!(unauthorized.status(), 401);

    let absent = fixture
        .post(SANDBOX_OWNER_WATERMARK_PATH, &fixture.runtime, None)
        .await;
    assert_eq!(absent.status(), 200);
    assert_eq!(
        absent.json::<SandboxOwnerWatermark>().await.unwrap(),
        SandboxOwnerWatermark {
            receiver: fixture.runtime.clone(),
            record: SandboxOwnerRecord::Absent,
        }
    );
    let owner = SandboxTransportOwner {
        protocol: layer3_adapter::owner_protocol::OWNER_PROTOCOL_VERSION,
        runtime: fixture.runtime.clone(),
        instance_id: "fixture-member".into(),
        epoch: 4,
    };
    confirm_sandbox(&fixture, &owner).await;
    fixture.restart().await;
    let refused = fixture
        .post(SANDBOX_OWNER_WATERMARK_PATH, &owner.runtime, None)
        .await;
    assert_eq!(refused.status(), 400);
    let present = fixture
        .post(SANDBOX_OWNER_WATERMARK_PATH, &fixture.runtime, None)
        .await;
    assert_eq!(present.status(), 200);
    assert_eq!(
        present.json::<SandboxOwnerWatermark>().await.unwrap(),
        SandboxOwnerWatermark {
            receiver: fixture.runtime.clone(),
            record: SandboxOwnerRecord::Present {
                owner,
                retired: false
            },
        }
    );
}
