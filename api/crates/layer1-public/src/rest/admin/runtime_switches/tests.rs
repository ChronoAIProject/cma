use axum::{
    body::{to_bytes, Body},
    http::Request,
};
use cma_runtime_policy::{
    RegistryV1, RuntimeSwitchKey, Scope, SnapshotCell, SnapshotVersion, SwitchValues,
};
use layer2_core::{
    resource_access::{CredentialContext, ResourceActor},
    runtime_switches::{
        memory::MemorySwitchStore, AuthorizedChange, ChangeReceipt, ChangeResult,
        RuntimeSwitchStore, StoredSwitches,
    },
    Authorization, SubjectId,
};
use serde_json::{json, Value};
use tower::ServiceExt;

use super::*;

const EPOCH: Uuid = Uuid::from_u128(1);
const OPERATION: Uuid = Uuid::from_u128(2);

fn fixture(writes: bool) -> (Router, Arc<MemorySwitchStore>, Arc<SnapshotCell>) {
    let uses_environment = !writes;
    let stored = StoredSwitches {
        version: SnapshotVersion::v1(EPOCH, Revision::ZERO),
        overrides: SwitchValues::default(),
    };
    let cell = Arc::new(if uses_environment {
        SnapshotCell::environment(
            Scope::AgentManager,
            RegistryV1::defaults(Scope::AgentManager),
        )
        .unwrap()
    } else {
        let cell = SnapshotCell::platform(Scope::AgentManager);
        cell.install(
            stored.snapshot().unwrap(),
            Instant::now(),
            std::time::Duration::ZERO,
        )
        .unwrap();
        cell
    });
    let store = Arc::new(MemorySwitchStore::seeded(stored));
    let service =
        RuntimeSwitchService::new(store.clone(), cell.clone()).with_writes_enabled(writes);
    (router(Arc::new(service)), store, cell)
}

pub(in crate::rest) fn scenario(
    name: &str,
) -> Option<crate::rest::public_contract_tests::Scenario> {
    let variant = name.strip_prefix("runtime_switches_")?;
    let (routes, _, cell) = fixture(variant != "environment");
    let failure = match variant.trim_end_matches("_auditor") {
        "unavailable" => Some(SwitchFailure::Unavailable),
        "malformed" => Some(SwitchFailure::Malformed),
        "uninitialized" => Some(SwitchFailure::Uninitialized),
        "unknown" => Some(SwitchFailure::Unknown(ChangeId {
            epoch: EPOCH,
            operation_id: OPERATION,
        })),
        _ => None,
    };
    let mut router = if let Some(failure) = failure {
        super::router(Arc::new(
            RuntimeSwitchService::new(Arc::new(UnavailableStore(failure)), cell)
                .with_writes_enabled(true),
        ))
    } else {
        routes
    };
    let subject = (variant != "anonymous").then_some("operator-fixture");
    let mut granted = Vec::new();
    if variant != "forbidden" {
        granted.push(Capability::ConfigurePlatform);
    }
    if variant.ends_with("auditor") {
        granted.push(Capability::ReadActivityLog);
    }
    let authorization = Authorization::new(granted);
    let source = if variant == "delegated" {
        CredentialSource::delegated("fixture-grant")
    } else {
        CredentialSource::Retained
    };
    if let Some(subject) = subject {
        router = router.layer(Extension(context(subject, authorization.clone(), source)));
    }
    if matches!(variant, "gateway" | "environment") {
        router = router.layer(Extension(VerifiedRuntimeSwitchReader::new()));
    }
    Some(crate::rest::public_contract_tests::Scenario {
        router,
        subject,
        authorization,
        symbols: Default::default(),
    })
}

fn context(subject: &str, authority: Authorization, source: CredentialSource) -> CallerContext {
    let subject = SubjectId::new(subject);
    CallerContext {
        credential_source: source,
        caller: Caller::new(subject.clone(), authority),
        credential: CredentialContext {
            issuer: "fixture".into(),
            subject: subject.clone(),
            credential_id: "fixture-context".into(),
        },
        actor: ResourceActor::Api {
            subject,
            delegation_id: None,
        },
        memberships: Vec::new(),
    }
}

fn request(
    method: &str,
    path: &str,
    body: &str,
    capabilities: &[Capability],
    source: CredentialSource,
) -> Request<Body> {
    let authority = Authorization::new(capabilities.iter().copied());
    Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .extension(crate::AuthenticatedSubject(SubjectId::new(
            "fixture-operator",
        )))
        .extension(context("fixture-operator", authority.clone(), source))
        .extension(authority)
        .body(Body::from(body.to_owned()))
        .unwrap()
}

#[tokio::test]
async fn malformed_changes_and_delegated_operator_leave_the_revision_untouched() {
    let (router, store, _) = fixture(true);
    let key = RuntimeSwitchKey::SilentSignIn.spec().name;
    let body = |set: &str, reset: &str, extra: &str| {
        format!(
            r#"{{"expected_epoch":"{EPOCH}","expected_revision":"0","operation_id":"{OPERATION}","set":{set},"reset_keys":{reset},"reason_code":"configure"{extra}}}"#
        )
    };
    let valid = format!(r#"{{"{key}":true}}"#);
    for invalid in [
        body(&format!(r#"{{"{key}":true,"{key}":false}}"#), "[]", ""),
        body(&format!(r#"{{"{key}":null}}"#), "[]", ""),
        body(&valid, &format!(r#"["{key}"]"#), ""),
        body(&valid, "[]", r#","actor":"spoofed""#),
        body(&valid, "[]", "").replace("\"0\"", "\"9223372036854775808\""),
    ] {
        let response = router
            .clone()
            .oneshot(request(
                "PATCH",
                SETTINGS_PATH,
                &invalid,
                &[Capability::ConfigurePlatform],
                CredentialSource::Retained,
            ))
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{invalid}"
        );
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
    }
    let response = router
        .clone()
        .oneshot(request(
            "PATCH",
            SETTINGS_PATH,
            &body(&valid, "[]", ""),
            &[Capability::ConfigurePlatform],
            CredentialSource::delegated("fixture-grant"),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let response = router
        .oneshot(request(
            "PATCH",
            SETTINGS_PATH,
            &" ".repeat(4097),
            &[Capability::ConfigurePlatform],
            CredentialSource::Retained,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(store.read().await.unwrap().version.revision, Revision::ZERO);
}

#[tokio::test]
async fn writes_and_reads_receipt_without_disclosing_actor_until_authorized() {
    let (router, _, _) = fixture(true);
    let body = json!({"expected_epoch":EPOCH,"expected_revision":"0","operation_id":OPERATION,
        "set": {(RuntimeSwitchKey::SilentSignIn.spec().name):true},"reset_keys":[],"reason_code":"configure"});
    let operator = [Capability::ConfigurePlatform];
    let response = router
        .clone()
        .oneshot(request(
            "PATCH",
            SETTINGS_PATH,
            &body.to_string(),
            &operator,
            CredentialSource::Retained,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let saved: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 8192).await.unwrap()).unwrap();
    assert_eq!(saved["version"]["revision"], "1");
    assert_eq!(saved["status"], "saved");
    assert!(saved.get("actor").is_none());
    let path = format!("{SETTINGS_PATH}/changes/{OPERATION}?epoch={EPOCH}");
    let response = router
        .clone()
        .oneshot(request(
            "GET",
            &path,
            "",
            &operator,
            CredentialSource::Retained,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let replay: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 8192).await.unwrap()).unwrap();
    assert_eq!(replay, saved);
    let auditor = [Capability::ConfigurePlatform, Capability::ReadActivityLog];
    let response = router
        .oneshot(request(
            "GET",
            &path,
            "",
            &auditor,
            CredentialSource::Retained,
        ))
        .await
        .unwrap();
    let audit: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 8192).await.unwrap()).unwrap();
    assert_eq!(audit["actor"], "fixture-operator");
}

struct UnavailableStore(SwitchFailure);

#[async_trait::async_trait]
impl RuntimeSwitchStore for UnavailableStore {
    async fn read(&self) -> Result<StoredSwitches, SwitchFailure> {
        Err(self.0.clone())
    }
    async fn change(&self, _: AuthorizedChange) -> Result<ChangeResult, SwitchFailure> {
        Err(self.0.clone())
    }
    async fn receipt(&self, _: ChangeId) -> Result<Option<ChangeReceipt>, SwitchFailure> {
        if matches!(self.0, SwitchFailure::Unknown(_)) {
            return Ok(None);
        }
        Err(self.0.clone())
    }
    async fn history(
        &self,
        _: Uuid,
        _: Revision,
        _: u32,
    ) -> Result<Vec<ChangeReceipt>, SwitchFailure> {
        Err(self.0.clone())
    }
}

#[tokio::test]
async fn legacy_settings_replace_and_reset_preserve_runtime_switches() {
    let (runtime, store, _) = fixture(true);
    let app = crate::rest::admin::tests::fixture(false).app.merge(runtime);
    let operator = [Capability::ConfigurePlatform];
    let change = json!({"expected_epoch":EPOCH,"expected_revision":"0","operation_id":OPERATION,
        "set": {(RuntimeSwitchKey::SilentSignIn.spec().name):true},"reset_keys":[],"reason_code":"configure"});
    let send = |method, path, body: &str| {
        app.clone().oneshot(request(
            method,
            path,
            body,
            &operator,
            CredentialSource::Retained,
        ))
    };
    assert_eq!(
        send("PATCH", SETTINGS_PATH, &change.to_string())
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let installed = store.read().await.unwrap();
    let receipt = store
        .receipt(ChangeId {
            epoch: EPOCH,
            operation_id: OPERATION,
        })
        .await
        .unwrap()
        .unwrap();
    let legacy = send("GET", "/api/v1/admin/settings", "").await.unwrap();
    assert_eq!(legacy.status(), StatusCode::OK);
    let response: Value =
        serde_json::from_slice(&to_bytes(legacy.into_body(), 64 * 1024).await.unwrap()).unwrap();
    let replace = json!({"expected_revision":0,"settings":response["settings"]});
    assert_eq!(
        send("PUT", "/api/v1/admin/settings", &replace.to_string())
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        send(
            "POST",
            "/api/v1/admin/settings/reset",
            r#"{"expected_revision":1}"#
        )
        .await
        .unwrap()
        .status(),
        StatusCode::OK
    );
    assert_eq!(store.read().await.unwrap(), installed);
    assert_eq!(store.receipt(receipt.id).await.unwrap(), Some(receipt));
}
