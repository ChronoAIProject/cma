use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use cma_runtime_wire::owner_protocol::*;
use cma_runtime_wire::wire::v4::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::Notify;

use super::*;
use crate::{
    link::v4_tests::{owner, Fixture},
    supervisor::mutation_fingerprint,
};

const SLOT: &str = "agent-1";
const PURGE: &str = "/runtime/agents/agent-1/purge";
const OPERATION: &str = "1111111111111111111111111111111111111111111111111111111111111101";

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>, Arc<Notify>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        self.1.notify_one();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Log {
    fn capture() -> (Self, tracing::subscriber::DefaultGuard) {
        let log = Self::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_max_level(tracing::Level::INFO)
            .with_writer(move || writer.clone())
            .finish();
        (log, tracing::subscriber::set_default(subscriber))
    }

    fn events(&self) -> Vec<String> {
        let output = self.0.lock().unwrap();
        std::str::from_utf8(&output)
            .unwrap()
            .lines()
            .filter(|line| line.contains("runtime fenced mutation"))
            .map(str::to_owned)
            .collect()
    }
}

fn assert_fields(event: &str, fields: &[&str]) {
    for field in fields {
        assert!(event.contains(field), "missing {field} in {event}");
    }
}

fn assert_redacted(event: &str, values: &[&str]) {
    for value in values {
        assert!(!event.contains(value), "leaked {value} in {event}");
    }
}

fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

async fn failure(response: reqwest::Response, status: StatusCode, code: &str) {
    assert_eq!(response.status(), status);
    assert_eq!(response.json::<Value>().await.unwrap()["code"], code);
}

#[tokio::test]
async fn runtime_mutation_observation_records_decoded_ingress_refusals() {
    let (log, _subscriber) = Log::capture();
    let mut fixture = Fixture::new().await;
    let valid = fixture.envelope(3, 1, true, json!({"rt_op_id": OPERATION, "slot": SLOT}));

    failure(
        fixture
            .post("/runtime/agents/private-path/purge", &valid, None)
            .await,
        StatusCode::BAD_REQUEST,
        "runtime_slot_mismatch",
    )
    .await;

    let mut missing = valid.clone();
    missing.as_object_mut().unwrap().remove("provenance");
    failure(
        fixture.post(PURGE, &missing, None).await,
        StatusCode::BAD_REQUEST,
        "runtime_mutation_identity",
    )
    .await;

    let mut invalid_target = valid.clone();
    invalid_target["provenance"]["workspace_id"] = Value::Null;
    failure(
        fixture.post(PURGE, &invalid_target, None).await,
        StatusCode::BAD_REQUEST,
        "runtime_mutation_identity",
    )
    .await;

    let malformed_owner = reqwest::Client::new()
        .post(format!("http://{}{PURGE}", fixture.address))
        .header("x-cma-runtime-token", &fixture.token)
        .header(OWNER_HEADER, "private-malformed-header")
        .json(&valid)
        .send()
        .await
        .unwrap();
    failure(
        malformed_owner,
        StatusCode::BAD_REQUEST,
        "manager_ownership_invalid",
    )
    .await;

    let invalid_fingerprint = fixture.envelope(
        3,
        1,
        true,
        json!({
            "rt_op_id": OPERATION,
            "install": {
                "operation_id": "fixture-private-install",
                "request_sha256": "invalid",
                "agent_id": SLOT,
                "skill": {
                    "id": "fixture-skill",
                    "archive_sha256": "a".repeat(64),
                    "source_url": "https://fixture.invalid/private-archive",
                }
            }
        }),
    );
    failure(
        fixture
            .post(
                "/runtime/control",
                &json!({"t": "install_skill", "d": invalid_fingerprint}),
                None,
            )
            .await,
        StatusCode::BAD_REQUEST,
        "runtime_mutation_payload",
    )
    .await;

    let old_boot = fixture.runtime.boot_id.clone();
    fixture.restart().await;
    failure(
        fixture.post(PURGE, &valid, None).await,
        StatusCode::BAD_REQUEST,
        "runtime_mutation_identity",
    )
    .await;

    let events = log.events();
    assert_eq!(events.len(), 6, "{events:#?}");
    assert_fields(
        &events[4],
        &[
            "action=\"install_skill\"",
            "outcome=\"runtime_mutation_payload\"",
            &digest(OPERATION),
        ],
    );
    assert_redacted(
        &events[4],
        &[
            "payload_digest=",
            "fixture-private-install",
            "private-archive",
        ],
    );
    for (event, code) in events[..4].iter().chain(&events[5..]).zip([
        "runtime_slot_mismatch",
        "runtime_mutation_identity",
        "runtime_mutation_identity",
        "manager_ownership_invalid",
        "runtime_mutation_identity",
    ]) {
        assert_fields(
            event,
            &[
                "action=\"purge_agent_slot\"",
                "outcome_kind=\"runtime_failure\"",
                &format!("outcome=\"{code}\""),
                &digest(OPERATION),
                &digest(SLOT),
                "protocol_version=\"4\"",
                "runtime_generation=1",
                "duration_us=",
            ],
        );
        assert_redacted(
            event,
            &[
                OPERATION,
                SLOT,
                "private-path",
                "private-malformed-header",
                &fixture.token,
                &fixture.runtime.home_identity,
            ],
        );
    }
    assert_fields(
        &events[5],
        &[&fixture.runtime.boot_id, "originating_fence=1"],
    );
    assert_redacted(&events[5], &[&old_boot, "confirmed_owner_epoch="]);
}

async fn confirm_sandbox(fixture: &Fixture, epoch: u64) -> SandboxTransportOwner {
    let owner = SandboxTransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        runtime: fixture.runtime.clone(),
        instance_id: format!("private-member-{epoch}"),
        epoch,
    };
    let challenge = fixture
        .post(SANDBOX_OWNER_CHALLENGE_PATH, &owner, None)
        .await;
    assert_eq!(challenge.status(), StatusCode::OK);
    let challenge: SandboxOwnerChallenge = challenge.json().await.unwrap();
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
    assert_eq!(response.status(), StatusCode::OK);
    owner
}

#[tokio::test]
async fn runtime_mutation_observation_records_slot_and_sandbox_takeovers() {
    let (log, _subscriber) = Log::capture();
    let fixture = Fixture::new().await;
    let slot_request =
        |fence| fixture.envelope(fence, 1, true, json!({"rt_op_id": OPERATION, "slot": SLOT}));
    let original = owner(10);
    fixture.confirm(&original).await;
    assert_eq!(
        fixture
            .post(PURGE, &slot_request(1), Some(&original))
            .await
            .status(),
        StatusCode::OK
    );
    let successor = owner(11);
    fixture.confirm(&successor).await;
    let replay = fixture
        .post(PURGE, &slot_request(4), Some(&successor))
        .await;
    assert_eq!(replay.status(), StatusCode::OK);
    let receipt: PurgeAgentSlotResponse = replay.json().await.unwrap();
    failure(
        fixture
            .post(PURGE, &slot_request(3), Some(&successor))
            .await,
        StatusCode::CONFLICT,
        "stale_fence",
    )
    .await;
    failure(
        fixture.post(PURGE, &slot_request(4), Some(&original)).await,
        StatusCode::BAD_REQUEST,
        "manager_ownership_stale",
    )
    .await;

    let sandbox_op = "2".repeat(64);
    let bootstrap = |fence, owner: &SandboxTransportOwner| {
        reqwest::Client::new()
            .post(format!("http://{}{BOOTSTRAP_PREPARED_RUNTIME_PATH}", fixture.address))
            .header("x-cma-runtime-token", &fixture.token)
            .header(SANDBOX_OWNER_HEADER, owner.header().unwrap())
            .json(&fixture.envelope(fence, 5, false, json!({
                "rt_op_id": sandbox_op,
                "install": {"commands": [], "timeout_s": 1, "total_timeout_s": 2, "output_limit": 1024},
            })))
            .send()
    };
    let original = confirm_sandbox(&fixture, 20).await;
    assert_eq!(
        bootstrap(5, &original).await.unwrap().status(),
        StatusCode::OK
    );
    let successor = confirm_sandbox(&fixture, 21).await;
    assert_eq!(
        bootstrap(8, &successor).await.unwrap().status(),
        StatusCode::OK
    );
    failure(
        bootstrap(7, &successor).await.unwrap(),
        StatusCode::CONFLICT,
        "stale_fence",
    )
    .await;

    let events = log.events();
    assert_eq!(events.len(), 7, "{events:#?}");
    assert_fields(
        &events[1],
        &[
            "outcome_kind=\"receipt\"",
            "outcome=\"accepted\"",
            " fence=4 ",
            "originating_fence=1",
            "confirmed_owner_epoch=11",
            &digest(SLOT),
            &digest("workspace-1"),
            &crate::command::hex(&mutation_fingerprint(&receipt.receipt).unwrap()),
        ],
    );
    let stale = MutationRefusal::StaleFence { current_fence: 4 };
    assert_fields(
        &events[2],
        &[
            "outcome_kind=\"refusal\"",
            "outcome=\"stale_fence\"",
            " fence=3 ",
            "current_fence=4",
            "originating_fence=1",
            "presented_owner_epoch=11",
            "confirmed_owner_epoch=11",
            &crate::command::hex(&mutation_fingerprint(&stale).unwrap()),
        ],
    );
    assert_fields(
        &events[3],
        &[
            "presented_owner_epoch=10",
            "outcome=\"manager_ownership_stale\"",
        ],
    );
    assert_redacted(&events[3], &["confirmed_owner_epoch="]);
    assert_fields(
        &events[5],
        &[
            " fence=8 ",
            "originating_fence=5",
            "confirmed_owner_epoch=21",
            &digest(&fixture.runtime.sandbox_id),
        ],
    );
    assert_fields(
        &events[6],
        &[
            " fence=7 ",
            "current_fence=8",
            "originating_fence=5",
            "confirmed_owner_epoch=21",
        ],
    );
    for event in &events[4..] {
        assert_redacted(
            event,
            &[
                "slot_digest=",
                &fixture.runtime.sandbox_id,
                &sandbox_op,
                "private-member",
                &fixture.token,
            ],
        );
    }
}

mod probe;
