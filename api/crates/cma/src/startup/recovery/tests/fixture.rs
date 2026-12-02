use super::*;
use base64::Engine as _;
use cma_service_migrations::{atomic_lifecycle, Release};
use dependency::profile;
use mongodb::{
    bson::{Bson, Document},
    options::ClientOptions,
    Client, Database,
};
use std::process::Stdio;
const NAME: &str =
    "startup::recovery::tests::mongo::readyz_50k_reaches_200_while_reconciliation_is_held";
pub(super) fn historical_sandbox(number: u32) -> Document {
    const AT: &str = "2020-01-01T00:00:00Z";
    let id = format!("sbx_fixture_{number:05}");
    let name = format!("retained fixture {number:05}");
    let status = ["active", "paused", "failed", "retired"][(number % 4) as usize];
    let owner = if number < 4 {
        "fixture-owner"
    } else {
        "retained-fixture-owner"
    };
    let mut record = doc! {
        "id": &id, "owner": owner, "status": status, "name": &name,
        "origin": {"type": "manual"},
        "profile": {"id": "sbp_fixture", "revision": 1_i64, "digest": "a".repeat(64),
            "content": {"cpu_millis": 1000, "memory_mib": 2048, "agent_provider": "codex",
                "model_access": "chronoai_managed", "max_workspaces": 4, "max_agents_per_workspace": 4}},
        "credential": {"key_generation": 0_i64, "delivered": false, "sign_in": "not_required"},
        "work": {"ready_at": AT, "next_fence": 1_i64, "attempts": 0},
        "limits": {"max_workspaces": 4, "max_agents_per_workspace": 4},
        "created_at": AT, "updated_at": AT, "last_activity_at": AT, "revision": 1_i64,
    };
    if status == "failed" {
        record.insert(
            "failure",
            doc! {"class": "fixture", "detail": "historical failure"},
        );
    }
    if status == "paused" {
        record.insert("lifecycle", generation::tests::paused_lifecycle(&id));
    }
    if status == "retired" {
        record.insert("retired_at", AT);
    }
    if number < 4 {
        mongodb::bson::deserialize_from_document::<layer2_core::sandbox::Sandbox>(record.clone())
            .unwrap()
            .validate()
            .unwrap();
    }
    let null = mongodb::bson::Bson::Null;
    doc! {
        "_id": &id, "owner": owner, "name": &name, "document_schema_version": 1_i64, "status": status,
        "shard_id": i32::from(atomic_lifecycle::sandbox_shard_id(&id)), "origin_type": "manual",
        "origin_launch_id": &null, "origin_operation_id": &null,
        "admission_name": &null, "admission_fingerprint": &null, "runtime_version": &null,
        "retired_at": record.get("retired_at").unwrap_or(&null), "purge_after": &null,
        "work_lease_expires_at": &null,
        "work_pending": false, "work_ready_at": AT, "updated_at": AT,
        "revision": 1_i64, "last_seq": 1_i64, "record": record,
    }
}
async fn fixture_user(db: &Database, uri: &str, user: &str, role: Document) -> url::Url {
    let role_name = role.get_str("createRole").unwrap().to_owned();
    db.run_command(role).await.unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    db.run_command(doc! {"createUser":user,"pwd":&password,"roles":[role_name]})
        .await
        .unwrap();
    let mut authenticated = url::Url::parse(uri).unwrap();
    authenticated.set_username(user).unwrap();
    authenticated.set_password(Some(&password)).unwrap();
    let connection_options: Vec<_> = authenticated
        .query_pairs()
        .into_owned()
        .filter(|(key, _)| !key.eq_ignore_ascii_case("authSource"))
        .collect();
    authenticated
        .query_pairs_mut()
        .clear()
        .extend_pairs(connection_options)
        .append_pair("authSource", db.name());
    authenticated
}

pub(in crate::startup::recovery) struct Fixture {
    pub db: Database,
    pub uri: String,
    pub(super) migration_db: Database,
    auth_key: String,
    files: std::path::PathBuf,
}
mod startup_schema;
impl Fixture {
    pub(super) async fn insert_marker(&self, schema: Bson) {
        let routes = self.db.collection::<Document>("runtime_backend_routes");
        let marker = doc! {
            "_id": "provider-routing-initialized:fixture", "deployment": "fixture", "document_schema_version": schema,
        };
        routes
            .insert_one(marker)
            .write_concern(mongodb::options::WriteConcern::majority())
            .await
            .unwrap();
    }

    pub(super) async fn seed_migrated_runtime_routes(&self, sandbox_count: u32) {
        crate::store::runtime_routing::MongoRuntimeRouting::open(&self.db, "fixture", false)
            .await
            .unwrap();
        let routes = self.db.collection::<Document>("runtime_backend_routes");
        let marker = doc! {"_id": "provider-routing-initialized:fixture"};
        assert!(routes.find_one(marker).await.unwrap().is_some());
        assert_eq!(
            routes
                .count_documents(doc! {"backend": "opensandbox"})
                .await
                .unwrap(),
            u64::from(sandbox_count)
        );
    }

    pub(super) async fn verify_receipt_types(&self) {
        let reader = Client::with_uri_str(&self.uri)
            .await
            .unwrap()
            .database(self.db.name());
        let ledger = self.db.collection::<Document>(atomic_lifecycle::LEDGER);
        let completion_id = format!("completed:{}", atomic_lifecycle::MIGRATION_ID);
        let completion = ledger
            .find_one(doc! {"_id": &completion_id})
            .await
            .unwrap()
            .unwrap();
        let attempt_id = completion.get_str("attempt").unwrap();
        let attempt = ledger
            .find_one(doc! {"_id": attempt_id})
            .await
            .unwrap()
            .unwrap();
        dependency::verify_lifecycle_schema(&reader).await.unwrap();
        let shared_fields = [
            "schema",
            "kind",
            "service",
            "migration",
            "checksum",
            "fence",
        ];
        for (original, specific_field) in [(&completion, "attempt"), (&attempt, "outcome")] {
            let id = original.get_str("_id").unwrap();
            for field in shared_fields.into_iter().chain([specific_field]) {
                let value = original.get(field).unwrap();
                let (wrong_type, wrong_value) = match value {
                    Bson::Int32(number) => {
                        (Bson::Int64(i64::from(*number)), Bson::Int32(number + 1))
                    }
                    Bson::Int64(number) => (
                        Bson::Int32(i32::try_from(*number).unwrap()),
                        Bson::Int64(number + 1),
                    ),
                    Bson::String(_) => (Bson::Int32(1), Bson::String("wrong-link".into())),
                    _ => panic!("unexpected BSON type for {field}"),
                };
                let filter = doc! {"_id": id};
                for replacement in [
                    None,
                    Some(Bson::Null),
                    Some(Bson::Array(vec![value.clone()])),
                    Some(wrong_type),
                    Some(wrong_value),
                ] {
                    let mut malformed = original.clone();
                    if let Some(replacement) = replacement {
                        malformed.insert(field, replacement);
                    } else {
                        malformed.remove(field);
                    }
                    ledger
                        .replace_one(filter.clone(), &malformed)
                        .await
                        .unwrap();
                    assert!(
                        dependency::verify_lifecycle_schema(&reader).await.is_err(),
                        "malformed receipt field {field} was accepted for {id}"
                    );
                }
                ledger.replace_one(filter, original).await.unwrap();
            }
        }
        dependency::verify_lifecycle_schema(&reader).await.unwrap();
    }

    pub(super) async fn pause_update<F, T>(
        &self,
        collection: &str,
        worker: impl FnOnce(Database) -> F,
    ) -> tokio::task::JoinHandle<T>
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        let admin = self.db.client().database("admin");
        let armed = admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": 1}, "data": {
                    "failCommands": ["update"], "appName": profile::APP,
                    "namespace": format!("{}.{collection}", self.db.name()),
                    "blockConnection": true, "blockTimeMS": 2_500,
                }
            })
            .await
            .unwrap();
        let count = armed
            .get_i64("count")
            .or_else(|_| armed.get_i32("count").map(i64::from))
            .unwrap();
        let mut options = ClientOptions::parse(&self.uri).await.unwrap();
        crate::store::transaction_barrier::bind(&mut options, self.db.name());
        let actor = Client::with_options(options)
            .unwrap()
            .database(self.db.name());
        let operation = tokio::spawn(worker(actor));
        admin.run_command(doc! {"waitForFailPoint": "failCommand", "timesEntered": count + 1, "maxTimeMS": 10_000})
            .await.unwrap();
        operation
    }

    pub(super) async fn verify_route_source_fence(&self, background: bool) {
        use crate::store::runtime_routing::MongoRuntimeRouting;
        use layer3_adapter::{hosted::RuntimeRoutingStore, provider_request_digest};

        let id = "sbx_fixture_00000";
        let mut source = historical_sandbox(0);
        source.insert("runtime_version", "fixture-image");
        let record = source.get_document_mut("record").unwrap();
        record.insert(
            "runtime",
            doc! {
                "runtime_id": "agent-sandbox:fixture:retained", "runtime_version": "fixture-image",
                "bound_at": "2020-01-01T00:00:00Z",
            },
        );
        record.insert(
            "lifecycle",
            doc! {"next_authority": 1_i64, "runtime_generation_high_water": 1_i64},
        );
        let sandboxes = self.db.collection::<Document>("sandboxes");
        sandboxes.insert_one(source).await.unwrap();

        let operation = self
            .pause_update("sandboxes", |actor| async move {
                if background {
                    MongoRuntimeRouting::open(&actor, "fixture", false)
                        .await
                        .unwrap();
                } else {
                    let routing = MongoRuntimeRouting::open_with_default_pool_holds(
                        &actor,
                        "fixture",
                        false,
                        Default::default(),
                    )
                    .await
                    .unwrap();
                    let error = routing.select(id, 1, false).await.unwrap_err();
                    assert!(error.to_string().contains("generation has been superseded"));
                }
            })
            .await;
        assert_eq!(
            sandboxes
                .update_one(
                    doc! {"_id": id},
                    doc! {
                        "$set": {"revision": 2_i64, "record.revision": 2_i64,
                            "record.lifecycle.runtime_generation_high_water": 2_i64,
                            "record.runtime.provision_generation": 2_i64},
                    }
                )
                .write_concern(mongodb::options::WriteConcern::majority())
                .await
                .unwrap()
                .matched_count,
            1
        );
        operation.await.unwrap();

        let routes = self.db.collection::<Document>("runtime_backend_routes");
        let key = |generation| doc! {"_id": provider_request_digest(&("fixture", id, generation)).unwrap()};
        assert!(routes.find_one(key(1_u64)).await.unwrap().is_none());
        let successor = routes.find_one(key(2_u64)).await.unwrap();
        if background {
            assert_eq!(
                successor.unwrap().get_str("backend").unwrap(),
                "agent-sandbox"
            );
        } else {
            assert!(successor.is_none());
        }
    }

    pub(in crate::startup::recovery) async fn start(count: u32, omit_ledger: bool) -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB required");
        let options = ClientOptions::parse(&uri).await.unwrap();
        assert!(options.repl_set_name.is_some());
        assert!(options.hosts.iter().all(|host| matches!(host,
            mongodb::options::ServerAddress::Tcp {host, ..}
                if matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1")
        )));
        let client = Client::with_options(options).unwrap();
        let id = uuid::Uuid::new_v4().simple().to_string();
        let db = client.database(&format!("cma_e1_{id}"));
        let operator_uri = fixture_user(
            &db,
            &uri,
            "fixture_operator",
            cma_service_migrations::operator_role(db.name(), atomic_lifecycle::LEDGER),
        )
        .await;
        let operator = Client::with_uri_str(operator_uri.as_str()).await.unwrap();
        atomic_lifecycle::runner(&operator.database(db.name()))
            .await
            .unwrap()
            .activate("Disposable fixture with drained legacy writers")
            .await
            .unwrap();

        let writer_uri = fixture_user(
            &db,
            &uri,
            "fixture_migrator",
            atomic_lifecycle::role(db.name(), true),
        )
        .await;
        let writer = Client::with_uri_str(writer_uri.as_str()).await.unwrap();
        let runner = atomic_lifecycle::runner(&writer.database(db.name()))
            .await
            .unwrap();
        let manifest = runner.manifest(atomic_lifecycle::MIGRATION_ID).unwrap();
        let image = format!(
            "ghcr.io/fixture/cma-agent-manager@sha256:{}",
            "b".repeat(64)
        );
        atomic_lifecycle::apply(
            &runner,
            &manifest.checksum(),
            Release {
                source: &"a".repeat(40),
                image: &image,
            },
        )
        .await
        .unwrap();
        let migration_db = startup_schema::provision(&db, &uri, count == 0).await;
        if count > 0 {
            crate::store::prepare_startup_floor_for_test(&db).await;
        }
        let sandboxes = db.collection::<Document>("sandboxes");
        for batch in (0..count).step_by(1000) {
            let rows = (batch..(batch + 1000).min(count)).map(historical_sandbox);
            sandboxes.insert_many(rows).await.unwrap();
        }
        let observed_count = sandboxes.estimated_document_count().await.unwrap();
        assert_eq!(observed_count, u64::from(count));
        let role = generation::tests::test_runtime_role(db.name(), omit_ledger);
        let mut uri = fixture_user(&db, &uri, "fixture", role).await;
        uri.query_pairs_mut().append_pair("appName", profile::APP);
        let files = std::env::temp_dir().join(format!("cma-e1-{id}"));
        std::fs::create_dir(&files).unwrap();
        std::fs::write(
            files.join("control.key"),
            "fixture-control-key-material-0000",
        )
        .unwrap();
        Self {
            db,
            migration_db,
            uri: uri.to_string(),
            auth_key: base64::engine::general_purpose::STANDARD.encode(id.as_bytes()),
            files,
        }
    }
    pub(in crate::startup::recovery) fn launch(
        &self,
        bind: &str,
        inventory: &str,
        authority: &str,
    ) -> tokio::process::Child {
        self.command(bind, inventory, authority).spawn().unwrap()
    }

    pub(in crate::startup::recovery) fn command(
        &self,
        bind: &str,
        inventory: &str,
        authority: &str,
    ) -> tokio::process::Command {
        let mut command = self.configured_command(
            std::env::current_exe().unwrap().into_os_string(),
            bind,
            inventory,
            authority,
        );
        command
            .args(["--exact", NAME, "--ignored", "--nocapture"])
            .env("RUST_MIN_STACK", "33554432")
            .env("CMA_E1_PROCESS_CHILD", "1");
        command
    }

    pub(super) fn launch_readiness_sample(
        &self,
        bind: &str,
        inventory: &str,
        authority: &str,
    ) -> tokio::process::Child {
        let Some(binary) = std::env::var_os("CMA_E1_PRODUCTION_BIN") else {
            return self.launch(bind, inventory, authority);
        };
        self.configured_command(binary, bind, inventory, authority)
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap()
    }

    fn configured_command(
        &self,
        binary: std::ffi::OsString,
        bind: &str,
        inventory: &str,
        authority: &str,
    ) -> tokio::process::Command {
        let kubeconfig = self.files.join("kubeconfig");
        let body = serde_json::json!({
            "apiVersion": "v1",
            "kind": "Config",
            "current-context": "fixture",
            "clusters": [{"name": "fixture", "cluster": {"server": format!("http://{inventory}")}}],
            "contexts": [{"name": "fixture", "context": {"cluster": "fixture", "user": "fixture"}}],
            "users": [{"name": "fixture", "user": {}}],
        });
        std::fs::write(&kubeconfig, serde_json::to_vec(&body).unwrap()).unwrap();
        let mut command = tokio::process::Command::new(binary);
        command
            .env_clear()
            .env("KUBECONFIG", kubeconfig)
            .env("CHRONO_SERVER_BIND", bind)
            .env("CHRONO_METRICS_BIND", "127.0.0.1:0")
            .env("CHRONO_SERVER_PUBLIC_URL", "https://fixture.example")
            .env("CHRONO_MONGODB_URI", &self.uri)
            .env("CHRONO_MONGODB_DATABASE", self.db.name())
            .env("CHRONO_MONGODB_AUTHORITY_MODE", authority)
            .env("CHRONO_SANDBOX_PROVIDER", "agent-sandbox")
            .env("CHRONO_RETAIN_OPENSANDBOX", "false")
            .env(
                "CHRONO_AGENT_SANDBOX_CONTROL_KEY_FILE",
                self.files.join("control.key"),
            )
            .env("CHRONO_AGENT_MANAGER_REPLICAS_ENABLED", "true")
            .env(
                "CHRONO_AGENT_MANAGER_RELAY_ADDRESS",
                format!("http://{bind}"),
            )
            .env("CHRONO_NATIVE_WARM_POOL_TARGET", "0")
            .env("CHRONO_AUTH_MODE", "trusted")
            .env("CHRONO_TRUSTED_SUBJECT", "fixture-owner")
            .env("CHRONO_AUTH_ENCRYPTION_KEY", &self.auth_key)
            .env("CHRONO_SANDBOX_NAMESPACE", "fixture")
            .env("CHRONO_DEPLOYMENT_ID", "fixture")
            .env(
                "CHRONO_SANDBOX_IMAGE",
                format!("ghcr.io/fixture/runtime@sha256:{}", "a".repeat(64)),
            )
            .env(
                "CHRONO_UPSTREAM_BASE_URL",
                "https://models.example/api/v1/proxy/s/model",
            )
            .env("CHRONO_UPSTREAM_WIRE_API", "responses")
            .env("CHRONO_PLATFORM_BASE_URL", "https://platform.example")
            .env("CHRONO_AM_STARTUP_HEALTH_SERVING_ENABLED", "true")
            .env("CHRONO_AGENT_MANAGER_FAILURE_CONTAINMENT_ENABLED", "true")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        command
    }

    pub(in crate::startup::recovery) async fn cleanup(self) {
        self.db.run_command(doc! {"profile":0}).await.unwrap();
        self.db.drop().await.unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.files).expect("remove disposable configuration");
    }
}
