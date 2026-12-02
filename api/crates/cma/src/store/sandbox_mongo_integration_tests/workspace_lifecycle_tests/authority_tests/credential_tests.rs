use super::*;
use crate::auth::keys::KeyIssuer;
use crate::dependency_test_support::{Exchange, Peer};
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::sandbox::{
    CredentialError, ManagedSandboxCredentials, OwnerTokenSource, SandboxCredentialController,
};
use crate::store::sandbox_credentials::MongoSandboxCredentialStore;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{ClaimedWork, WorkAuthority};
use serde_json::{json, Value};
use std::sync::Arc;

mod acknowledgements;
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
        row.work = SandboxWorkState::settled(at(-1));
        if !enabled {
            // Exercise retained ordinary custody without an admitted numbered operation.
            row.hydrate_operation_lease(None);
        }
        if origin.is_some() {
            assert!(enabled);
            row.origin = SandboxOrigin::Lifecycle {
                operation_id: "fixture-operation".into(),
            };
            row.profile.content.runtime_image = Some(format!(
                "registry.example/runtime@sha256:{}",
                "a".repeat(64)
            ));
        }
        row.profile.digest = layer2_core::profiles::content_digest(&row.profile.content).unwrap();
        let sandbox_id = row.id.clone();
        let (claim, operation) = if enabled {
            store.install_sandbox_admission_routing_fixture().unwrap();
            crate::store::sandbox_mongo_integration_tests::workspace_admission_tests::seed_fixture_default_profiles(&store).await;
            let name = SandboxAdmissionName::Exact(row.name.clone());
            let admission = SandboxAdmission::new(row, name, 1, at(0)).unwrap();
            let SandboxAdmissionResult::Created(mut parent) =
                store.admit_sandbox(admission).await.unwrap()
            else {
                panic!("fixture must admit a fresh managed Sandbox");
            };
            let operation = store
                .read_admitted_sandbox_operation(
                    &sandbox_id,
                    layer2_core::sandbox_shard_id(sandbox_id.as_str()),
                )
                .await
                .unwrap()
                .unwrap();
            assert_eq!(operation.lease.op_kind, MajorOpKind::ProvisionSandbox);
            assert_eq!(parent.operation_lease(), Some(&operation.lease));
            assert_eq!(
                operation.lease.originating_fence(),
                operation.lease.op_fence
            );
            assert_create_mint_guard(&client, &store, &parent, &operation).await;

            if let Some(origin) = origin {
                use crate::store::work_schema::floor;
                use layer2_core::sandbox::SandboxRuntimeImageOrigin::ManagedMachine;

                // Represent the retained image-origin rows after real create admission,
                // preserving its operation and initial managed mint guard.
                parent.lifecycle.runtime_image_origin = Some(origin);
                let fields = crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap();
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
                let updated = Kind::Sandbox
                    .rows(&store)
                    .update_one(
                        doc! {"_id": sandbox_id.as_str(), "op_lease.op_id": &operation.lease.op_id,
                        "op_lease.op_fence": i64::try_from(operation.lease.op_fence).unwrap()},
                        doc! {"$set": fields},
                    )
                    .session(&mut session)
                    .await
                    .unwrap();
                assert_eq!(updated.matched_count, 1);
                session.commit_transaction().await.unwrap();
            }
            let claim = store.get_sandbox(&sandbox_id).await.unwrap().unwrap();
            assert_eq!(claim, parent);
            (claim, Some(operation))
        } else {
            // These cases begin with already-retained ordinary custody.
            // New provisioning no longer admits an ordinary work claim.
            let claimed_at = at(0);
            row.work
                .claim("original".into(), &claimed_at, at(15))
                .unwrap();
            row.revision += 1;
            row.updated_at = claimed_at;
            let mut document = crate::store::sandboxes::sandbox_document(&row, 0).unwrap();
            // Keep the historical mint discriminator in the stored fixture for
            // the migration reader. The current domain type omits this field.
            document
                .get_document_mut("record")
                .unwrap()
                .get_document_mut("work")
                .unwrap()
                .insert("step", doc! {"kind": "mint_initial_credential"});
            store.sandboxes.insert_one(document).await.unwrap();
            assert_eq!(
                store.get_sandbox(&sandbox_id).await.unwrap(),
                Some(row.clone())
            );
            (row, None)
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
        self.issue_with(
            self.store.clone(),
            self.custody.clone(),
            self.controller.clone(),
            generation,
        )
    }

    fn issue_with(
        &self,
        store: MongoSandboxStore,
        custody: Arc<MongoSandboxCredentialStore>,
        controller: Arc<ManagedSandboxCredentials>,
        generation: u64,
    ) -> tokio::task::JoinHandle<
        Result<Result<CredentialMaterial, CredentialError>, SandboxStoreError>,
    > {
        let claim = self.claim.clone();
        let operation = self.operation.clone();
        tokio::spawn(async move {
            if let Some(operation) = operation {
                // Initial create fixes generation 1 in its admitted operation.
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

async fn assert_create_mint_guard(
    client: &Client,
    store: &MongoSandboxStore,
    parent: &Sandbox,
    operation: &OperationContext,
) {
    use crate::store::outbox_debts::{DebtResource, GuardRef, Origin};
    use layer2_core::{CompensationDebtKind, OutboxStatus};

    let origin = Origin {
        resource: DebtResource::Sandbox(parent.id.clone()),
        sandbox_id: parent.id.clone(),
        owner_id: parent.owner.clone(),
        op_id: operation.lease.op_id.clone(),
        op_fence: operation.lease.originating_fence(),
        write_fence: operation.lease.op_fence,
    };
    let guard = GuardRef {
        debt_key: origin.debt_key(CompensationDebtKind::CredentialRevoke),
        mint_key: operation.keys().credential_issuance_key(),
        origin,
    };
    let mut session = client.start_session().await.unwrap();
    let row = store
        .outbox_debts()
        .read_guard(&mut session, &guard)
        .await
        .unwrap();
    assert_eq!(
        row.get_str("status").unwrap(),
        OutboxStatus::GuardPending.as_str()
    );
    assert_eq!(row.get_str("op_id").unwrap(), operation.lease.op_id);
    assert_eq!(
        row.get_i64("op_fence").unwrap(),
        i64::try_from(operation.lease.originating_fence()).unwrap()
    );
    assert_eq!(
        row.get_document("payload")
            .unwrap()
            .get_str("mint_op_id")
            .unwrap(),
        guard.mint_key.as_str()
    );
}

fn accepted(request: Exchange) -> String {
    let secret = format!("fixture_{}", uuid::Uuid::new_v4().simple());
    request.json(json!({"id":"fixture-provider-key","full_key":&secret,
        "scopes":"proxy read","state_version":7,"allowed_service_ids":["fixture-service-id"],
        "allowed_node_ids":["fixture-node"],"allow_all_services":false,"allow_all_nodes":false,
        "allow_auto_connected_services":false}));
    secret
}
