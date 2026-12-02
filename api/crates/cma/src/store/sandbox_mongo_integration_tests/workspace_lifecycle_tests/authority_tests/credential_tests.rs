use super::*;
use crate::auth::keys::KeyIssuer;
use crate::dependency_test_support::{Exchange, Peer};
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, QuiescenceTarget,
};
use crate::sandbox::{
    CredentialError, ManagedSandboxCredentials, OwnerTokenSource, SandboxCredentialController,
};
use crate::store::outbox_debts::{DebtResource, DebtWriter, Origin};
use crate::store::sandbox_credentials::MongoSandboxCredentialStore;
use crate::store::transaction_terminal::GuardedTerminal;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{ClaimedWork, WorkAuthority};
use serde_json::{json, Value};
use std::sync::Arc;

mod acknowledgements;
mod late_mint_cleanup;
mod legacy_admission_tests;
mod legacy_tests;
mod observation_tests;
mod purge_owner_tests;
mod responsibility_tests;
mod retirement_fixture;
mod retirement_tests;
mod snapshot_tests;
mod uncertainty;

struct Tokens;
#[async_trait::async_trait]
impl OwnerTokenSource for Tokens {
    async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
        Ok(Some(SecretValue::new(format!(
            "fixture-{}",
            uuid::Uuid::new_v4()
        ))))
    }
}

struct Fixture {
    client: Client,
    name: String,
    key: AuthEncryptionKey,
    store: MongoSandboxStore,
    custody: Arc<MongoSandboxCredentialStore>,
    issuer: Arc<KeyIssuer>,
    controller: Arc<ManagedSandboxCredentials>,
    peer: Peer,
    claim: Sandbox,
    operation: Option<OperationContext>,
}

impl Fixture {
    async fn new(suffix: &str) -> Self {
        Self::new_mode(suffix, true).await
    }

    async fn new_mode(suffix: &str, enabled: bool) -> Self {
        Self::new_with_image_origin(suffix, enabled, None).await
    }

    async fn new_with_image_origin(
        suffix: &str,
        enabled: bool,
        origin: Option<layer2_core::sandbox::SandboxRuntimeImageOrigin>,
    ) -> Self {
        use base64::Engine;
        use ring::rand::{SecureRandom, SystemRandom};
        let (client, name) = database(suffix).await;
        let mut bytes = [0; 32];
        SystemRandom::new().fill(&mut bytes).unwrap();
        let key = AuthEncryptionKey::from_base64(
            &base64::engine::general_purpose::STANDARD.encode(bytes),
        )
        .unwrap();
        let store = MongoSandboxStore::open(&client, &name)
            .await
            .unwrap()
            .with_renewable_work(enabled);
        let mut row = provisioning_sandbox(Kind::Sandbox.id());
        row.credential.reaches = vec![layer2_core::ServiceId::new("fixture-service")];
        row.profile.content.service_scopes = row.credential.reaches.clone();
        row.work = if enabled {
            SandboxWorkState::settled(at(-1))
        } else {
            // Retained rows exercise legacy mint reconciliation and refusal.
            let mut snapshot = serde_json::to_value(SandboxWorkState::settled(at(-1))).unwrap();
            snapshot["step"] = json!({"kind": "mint_initial_credential"});
            serde_json::from_value(snapshot).unwrap()
        };
        if let Some(origin) = origin {
            use crate::store::work_schema::floor;
            use layer2_core::sandbox::SandboxRuntimeImageOrigin::ManagedMachine;

            row.origin = layer2_core::sandbox::SandboxOrigin::Lifecycle {
                operation_id: "fixture-operation".into(),
            };
            row.profile.content.runtime_image = Some(format!(
                "registry.example/runtime@sha256:{}",
                "a".repeat(64)
            ));
            row.lifecycle.runtime_image_origin = Some(origin);
            row.profile.digest =
                layer2_core::profiles::content_digest(&row.profile.content).unwrap();
            let name = SandboxAdmissionName::Exact(row.name.clone());
            let admission = SandboxAdmission::new(row, name, 1, at(0)).unwrap();
            let document = crate::store::sandboxes::admitted_sandbox_document(
                &admission.sandbox,
                0,
                &admission.name,
                &admission.admission_fingerprint,
            )
            .unwrap();
            let mut session = client.start_session().await.unwrap();
            session.start_transaction().await.unwrap();
            if origin == ManagedMachine {
                floor::retain_managed_machine_origin(&store, &mut session)
                    .await
                    .unwrap();
            } else {
                floor::retain_runtime_image_origin(&store, &mut session)
                    .await
                    .unwrap();
            }
            Kind::Sandbox
                .rows(&store)
                .insert_one(document)
                .session(&mut session)
                .await
                .unwrap();
            session.commit_transaction().await.unwrap();
        } else {
            store.create_sandbox(row).await.unwrap();
        }
        let sandbox_id = SandboxId(Kind::Sandbox.id().into());
        let (claim, operation) = if enabled {
            let now = store
                .sandbox_phases("provisioning")
                .server_time_ms()
                .await
                .unwrap();
            let operation = OperationContext {
                sandbox_id: sandbox_id.clone(),
                resource: OperationResource::Sandbox,
                lease: ActiveOpLease::successor(
                    None,
                    "fixture-create-mint".into(),
                    MajorOpKind::ProvisionSandbox,
                    "original".into(),
                    now,
                )
                .unwrap(),
                owner_epoch: 1,
                runtime_generation: 1,
                attempt: 0,
                quiescence_target: QuiescenceTarget::Allocation {
                    allocation_id: sandbox_id.to_string(),
                    claim: None,
                    controller: None,
                },
            };
            Kind::Sandbox.set(&store, doc! {
                "op_lease": mongodb::bson::serialize_to_document(&operation.lease).unwrap(),
                "owner_epoch": 1_i64,
                "runtime_generation": 1_i64,
                "op_attempt": 0_i64,
                "op_quiescence_target": mongodb::bson::serialize_to_document(&operation.quiescence_target).unwrap(),
            }).await;
            let claim = store.get_sandbox(&sandbox_id).await.unwrap().unwrap();
            let origin = Origin {
                resource: DebtResource::Sandbox(sandbox_id.clone()),
                sandbox_id: sandbox_id.clone(),
                owner_id: claim.owner.clone(),
                op_id: operation.lease.op_id.clone(),
                op_fence: operation.lease.originating_fence(),
                write_fence: operation.lease.op_fence,
            };
            let mut session = client.start_session().await.unwrap();
            session.start_transaction().await.unwrap();
            store
                .outbox_debts()
                .put_guard(
                    &mut session,
                    &origin,
                    &operation.keys().credential_issuance_key(),
                    now,
                )
                .await
                .unwrap();
            session.commit_guarded().await.unwrap();
            (claim, Some(operation))
        } else {
            let claim = store
                .claim_sandbox_work(&sandbox_id, "original", at(0), at(15))
                .await
                .unwrap()
                .unwrap();
            (claim, None)
        };
        assert_eq!(claim.status, SandboxStatus::Provisioning);
        let custody = Arc::new(
            MongoSandboxCredentialStore::open(&client, &name, "work-contract", &key)
                .await
                .unwrap(),
        );
        let peer = Peer::start().await;
        let issuer = Arc::new(KeyIssuer::new(
            reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .build()
                .unwrap(),
            &peer.origin,
            "work-contract",
        ));
        let controller =
            ManagedSandboxCredentials::new(issuer.clone(), Arc::new(Tokens), custody.clone());
        Self {
            client,
            name,
            key,
            store,
            custody,
            issuer,
            controller,
            peer,
            claim,
            operation,
        }
    }

    fn issue(
        &self,
        generation: u64,
    ) -> tokio::task::JoinHandle<
        Result<Result<CredentialMaterial, CredentialError>, SandboxStoreError>,
    > {
        self.issue_with(self.store.clone(), self.controller.clone(), generation)
    }

    fn issue_with(
        &self,
        store: MongoSandboxStore,
        controller: Arc<ManagedSandboxCredentials>,
        generation: u64,
    ) -> tokio::task::JoinHandle<
        Result<Result<CredentialMaterial, CredentialError>, SandboxStoreError>,
    > {
        let claim = self.claim.clone();
        let operation = self.operation.clone();
        let custody = self.custody.clone();
        tokio::spawn(async move {
            if let Some(operation) = operation {
                if generation != 1 {
                    return Ok(Err(CredentialError::Uncertain));
                }
                return Ok(controller
                    .issue_for_create(&custody, &claim, &operation, SystemTime::now())
                    .await);
            }
            WorkAuthority::new(
                ClaimedWork::Sandbox(Box::new(claim.clone())),
                tokio::time::Instant::now(),
            )
            .run(
                async {
                    Ok(controller
                        .issue(&claim, generation, SystemTime::now())
                        .await)
                },
                || async { store.renew_sandbox_authority(&claim, &at(0), &at(15)).await },
            )
            .await
        })
    }

    async fn prepare(&mut self) -> Exchange {
        let services = self.peer.next().await;
        assert_eq!(services.uri.path(), "/api/v1/user-services");
        services
            .json(json!([{"id":"fixture-service-id","slug":"fixture-service","is_active":true}]));
        let scope = self.peer.next().await;
        assert_eq!(scope.uri.path(), "/api/v1/api-keys/scope-plan");
        let body: Value = serde_json::from_slice(&scope.body).unwrap();
        scope.json(crate::auth::keys::scope_plan_fixture(
            self.claim.owner.as_str(),
            &body,
            &["fixture-node"],
        ));
        let mint = self.peer.next().await;
        assert_eq!(mint.uri.path(), "/api/v1/api-keys");
        assert_eq!(mint.method, axum::http::Method::POST);
        mint
    }

    async fn takeover(&mut self) {
        // Store-contract test only: the two-process timing runner uses natural
        // expiry. Independent clients and an expired predecessor are real here.
        let independent = peer(&self.name).await;
        if let Some(mut predecessor) = self.operation.take() {
            predecessor.lease.lease_until_ms = 0;
            Kind::Sandbox
                .set(&independent, doc! {"op_lease.lease_until_ms": 0_i64})
                .await;
            let result = independent
                .sandbox_phases("provisioning")
                .claim_expired_operation(&predecessor, "successor", predecessor.owner_epoch + 1)
                .await
                .unwrap();
            let successor = match result {
                Confirmed::Applied(operation) | Confirmed::Replayed(operation) => operation,
                other => panic!("expected takeover, got {other:?}"),
            };
            assert_eq!(successor.lease.op_fence, predecessor.lease.op_fence + 1);
            self.operation = Some(successor);
            self.claim = independent
                .get_sandbox(&self.claim.id)
                .await
                .unwrap()
                .unwrap();
        } else {
            Kind::Sandbox
                .set(
                    &independent,
                    doc! {
                        "work_lease_expires_at": at(-1), "record.work.lease.expires_at": at(-1),
                    },
                )
                .await;
            self.claim = independent
                .claim_sandbox_work(&self.claim.id, "successor", at(0), at(15))
                .await
                .unwrap()
                .unwrap();
        }
        self.store = independent;
        let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        self.custody = Arc::new(
            MongoSandboxCredentialStore::open(&client, &self.name, "work-contract", &self.key)
                .await
                .unwrap(),
        );
        self.controller = ManagedSandboxCredentials::new(
            self.issuer.clone(),
            Arc::new(Tokens),
            self.custody.clone(),
        );
    }

    async fn use_custody_app(&mut self, app: &str) {
        let mut options =
            ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap())
                .await
                .unwrap();
        options.app_name = Some(app.into());
        let client = Client::with_options(options).unwrap();
        self.custody = Arc::new(
            MongoSandboxCredentialStore::open(&client, &self.name, "work-contract", &self.key)
                .await
                .unwrap(),
        );
        self.controller = ManagedSandboxCredentials::new(
            self.issuer.clone(),
            Arc::new(Tokens),
            self.custody.clone(),
        );
    }

    async fn commit_failpoint(&self, app: &str, delay_ms: i32) {
        self.client
            .database("admin")
            .run_command(doc! {
                "configureFailPoint":"failCommand", "mode":"alwaysOn",
                "data":{"failCommands":["commitTransaction"],"appName":app,
                    "blockConnection":true,"blockTimeMS":delay_ms,
                    "writeConcernError":{"code":50_i32,"codeName":"MaxTimeMSExpired",
                        "errmsg":"fixture lost custody acknowledgement"}}
            })
            .await
            .unwrap();
    }

    async fn clear_failpoint(&self) {
        self.client
            .database("admin")
            .run_command(doc! {
                "configureFailPoint":"failCommand", "mode":"off"
            })
            .await
            .unwrap();
    }

    async fn due_observation(&self) {
        self.client
            .database(&self.name)
            .collection::<Document>("sandbox_credential_issuance")
            .update_one(
                doc! {"_id":self.claim.id.as_str()},
                doc! {"$set":{"record.next_check_at":at(-1)}},
            )
            .await
            .unwrap();
    }

    async fn cleanup(self) {
        self.client.database(&self.name).drop().await.unwrap();
    }
}

fn accepted(request: Exchange) -> String {
    let secret = format!("fixture_{}", uuid::Uuid::new_v4().simple());
    request.json(json!({"id":"fixture-provider-key","full_key":&secret,
        "scopes":"proxy read","state_version":7,"allowed_service_ids":["fixture-service-id"],
        "allowed_node_ids":["fixture-node"],"allow_all_services":false,"allow_all_nodes":false,
        "allow_auto_connected_services":false}));
    secret
}
