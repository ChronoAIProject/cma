use super::*;
use reqwest::StatusCode;

pub(super) mod mongo {
    use super::*;
    use base64::Engine as _;
    use cma_service_migrations::{lifecycle_v2, Release};
    use dependency::profile;
    pub(in crate::startup::recovery) use generation::tests::bind_test_address;
    use mongodb::{bson::Document, options::ClientOptions, Client, Database};
    use std::process::Stdio;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn generated_runtime_role_controls_readiness_in_both_authority_modes() {
        mongo_regressions::generated_runtime_role_controls_readiness_in_both_authority_modes()
            .await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn expired_mongo_membership_recovers_while_pool_work_is_held() {
        mongo_regressions::expired_mongo_membership_recovers_while_pool_work_is_held().await;
    }

    const COUNT: u32 = 50_000;
    const NAME: &str =
        "startup::recovery::tests::mongo::readyz_50k_reaches_200_while_reconciliation_is_held";

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn readyz_50k_reaches_200_while_reconciliation_is_held() {
        if std::env::var_os("CMA_E1_PROCESS_CHILD").is_some() {
            crate::startup::run_fixture_process().await;
            return;
        }
        let fixture = Fixture::start(COUNT, false).await;
        let (release, held) = watch::channel(false);
        let (inventory_seen, mut observed) = watch::channel(0_u32);
        let stub = Router::new().fallback_service(get(move |path: axum::extract::OriginalUri| {
            let mut held = held.clone();
            let inventory_seen = inventory_seen.clone();
            async move {
                assert!(path.path().starts_with("/apis/"));
                if path.path().ends_with("/sandboxes") {
                    inventory_seen.send_modify(|calls| *calls += 1);
                    held.wait_for(|released| *released).await.unwrap();
                }
                axum::Json(serde_json::json!({
                    "apiVersion": "v1", "kind": "List", "metadata": {}, "items": [],
                }))
            }
        }));
        let inventory = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let inventory_addr = inventory.local_addr().unwrap();
        let surface = tokio::spawn(async move { axum::serve(inventory, stub).await.unwrap() });
        let bind = bind_test_address();
        let origin = format!("http://{bind}");
        let launched = profile::clock(&fixture.db).await;
        let started = Instant::now();
        let mut process = fixture.launch(&bind, &inventory_addr.to_string(), "isolated");
        let http = http();
        let first = until_ready(&http, &origin, "/readyz", &mut process, started).await;
        let first_response = profile::clock(&fixture.db).await;
        let ready = until_ready(&http, &origin, "/ready", &mut process, started).await;
        timeout(
            Duration::from_secs(5),
            observed.wait_for(|count| *count > 0),
        )
        .await
        .expect("supervised reconciliation must call inventory")
        .unwrap();
        assert!(
            !*release.borrow(),
            "inventory stays held across both readiness responses"
        );
        profile::assert_no_historical_scan(&fixture.db, launched, first_response).await;
        let admitted = http
            .get(format!("{origin}/api/v1/sandboxes/sbx_fixture_00000"))
            .send()
            .await
            .unwrap();
        assert_eq!(admitted.status(), StatusCode::OK);
        let before = historical_sandbox(0);
        assert_eq!(
            fixture
                .db
                .collection::<Document>("sandboxes")
                .find_one(doc! {"_id": "sbx_fixture_00000"})
                .await
                .unwrap(),
            Some(before),
            "reading readiness cannot advance any resource fence",
        );
        let before_control = profile::clock(&fixture.db).await;
        tokio::time::sleep(Duration::from_millis(2)).await;
        let control = Client::with_uri_str(&fixture.uri)
            .await
            .unwrap()
            .database(fixture.db.name());
        control
            .collection::<Document>("sandboxes")
            .find_one(doc! {"document_schema_version": 1_i64})
            .sort(doc! {"_id": 1})
            .await
            .unwrap()
            .unwrap();
        assert!(profile::authority_read_after(&fixture.db, before_control).await);
        let released_at = profile::clock(&fixture.db).await;
        assert!(!profile::authority_read_after(&fixture.db, released_at).await);
        tokio::time::sleep(Duration::from_millis(2)).await;
        release.send_replace(true);
        timeout(Duration::from_secs(10), async {
            while !profile::authority_read_after(&fixture.db, released_at).await {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("reconciliation reads authority after inventory is released");
        println!(
            "records={COUNT} process_pid={} readyz_http_200_ms={} ready_http_200_ms={}",
            process.id().unwrap(),
            first.as_millis(),
            ready.as_millis()
        );
        process.kill().await.unwrap();
        surface.abort();
        assert!(surface.await.unwrap_err().is_cancelled());
        fixture.cleanup().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn missing_index_or_membership_refuses_readyz() {
        for missing_index in [true, false] {
            let fixture = Fixture::start(0, false).await;
            let expected_error = if missing_index {
                fixture
                    .db
                    .collection::<Document>(lifecycle_v2::OUTBOX_DEBTS)
                    .drop_index("debt_key_1")
                    .await
                    .unwrap();
                "Required lifecycle indexes are missing"
            } else {
                fixture
                    .db
                    .create_collection("cma_agent_manager_members")
                    .validator(doc! {"_id": {"$exists": false}})
                    .await
                    .unwrap();
                "Agent Manager membership registration failed"
            };
            let (address, surface) = mongo_regressions::provider().await;
            let bind = bind_test_address();
            let mut process = fixture.launch(&bind, &address.to_string(), "isolated");
            let http = http();
            let endpoint = format!("http://{bind}");
            timeout(Duration::from_secs(10), async {
                loop {
                    for path in ["/ready", "/readyz"] {
                        if let Ok(response) = http.get(format!("{endpoint}{path}")).send().await {
                            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
                        }
                    }
                    if process.try_wait().unwrap().is_some() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
            let output = process.wait_with_output().await.unwrap();
            assert!(!output.status.success());
            assert!(
                String::from_utf8_lossy(&output.stderr).contains(expected_error),
                "candidate did not refuse for the expected prerequisite: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            surface.abort();
            assert!(surface.await.unwrap_err().is_cancelled());
            fixture.cleanup().await;
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set with failpoints"]
    async fn delayed_schema_read_recovers_in_the_same_process() {
        let fixture = Fixture::start(0, false).await;
        let (provider, surface) = mongo_regressions::provider().await;
        let bind = bind_test_address();
        let namespace = format!("{}.{}", fixture.db.name(), lifecycle_v2::LEDGER);
        for failure in [
            doc! {"blockConnection":true,"blockTimeMS":5_000},
            doc! {"errorCode":50},
        ] {
            let mut fault =
                doc! {"failCommands":["find"],"appName":profile::APP,"namespace":&namespace};
            fault.extend(failure);
            verify_schema_retry(&fixture.db, &bind, http(), fault, || {
                fixture.launch(&bind, &provider.to_string(), "isolated")
            })
            .await;
        }
        surface.abort();
        fixture.cleanup().await;
    }

    pub(in crate::startup::recovery) async fn until_ready(
        http: &reqwest::Client,
        origin: &str,
        path: &str,
        child: &mut tokio::process::Child,
        started: Instant,
    ) -> Duration {
        timeout_at(Clock::from_std(started) + Duration::from_secs(2), async {
            loop {
                assert!(
                    child.try_wait().unwrap().is_none(),
                    "execution process exited before readiness"
                );
                if let Ok(response) = http.get(format!("{origin}{path}")).send().await {
                    if response.status() == StatusCode::OK {
                        assert_eq!(
                            response.json::<serde_json::Value>().await.unwrap()["status"],
                            "ready"
                        );
                        break started.elapsed();
                    }
                    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("fresh execution process must publish readiness within two seconds")
    }

    pub(in crate::startup::recovery) fn http() -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(300))
            .build()
            .unwrap()
    }

    fn historical_sandbox(number: u32) -> Document {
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
            "work": {"step": {"kind": "none"}, "ready_at": AT, "next_fence": 1_i64, "attempts": 0},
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
            mongodb::bson::deserialize_from_document::<layer2_core::sandbox::Sandbox>(
                record.clone(),
            )
            .unwrap()
            .validate()
            .unwrap();
        }
        let null = mongodb::bson::Bson::Null;
        doc! {
            "_id": &id, "owner": owner, "name": &name, "document_schema_version": 1_i64, "status": status,
            "shard_id": i32::from(lifecycle_v2::sandbox_shard_id(&id)), "origin_type": "manual",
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
        auth_key: String,
        files: std::path::PathBuf,
    }

    impl Fixture {
        pub(in crate::startup::recovery) async fn start(count: u32, omit_ledger: bool) -> Self {
            let uri =
                std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB required");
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
                cma_service_migrations::operator_role(db.name(), lifecycle_v2::LEDGER),
            )
            .await;
            let operator = Client::with_uri_str(operator_uri.as_str()).await.unwrap();
            lifecycle_v2::runner(&operator.database(db.name()))
                .await
                .unwrap()
                .activate("Disposable fixture with drained legacy writers")
                .await
                .unwrap();

            let writer_uri = fixture_user(
                &db,
                &uri,
                "fixture_migrator",
                lifecycle_v2::role(db.name(), true),
            )
            .await;
            let writer = Client::with_uri_str(writer_uri.as_str()).await.unwrap();
            let runner = lifecycle_v2::runner(&writer.database(db.name()))
                .await
                .unwrap();
            let manifest = runner.manifest(lifecycle_v2::MIGRATION_ID).unwrap();
            let image = format!(
                "ghcr.io/fixture/cma-agent-manager@sha256:{}",
                "b".repeat(64)
            );
            lifecycle_v2::apply(
                &runner,
                &manifest.checksum(),
                Release {
                    source: &"a".repeat(40),
                    image: &image,
                },
            )
            .await
            .unwrap();
            if count > 0 {
                generation::tests::prepare_historical_store(&db).await;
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
            db.run_command(doc! {"profile": 2}).await.unwrap();
            Self {
                db,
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
            let mut command = tokio::process::Command::new(std::env::current_exe().unwrap());
            command
                .args(["--exact", NAME, "--ignored", "--nocapture"])
                .env_clear()
                .env("RUST_MIN_STACK", "33554432")
                .env("KUBECONFIG", kubeconfig)
                .env("CMA_E1_PROCESS_CHILD", "1")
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
}
