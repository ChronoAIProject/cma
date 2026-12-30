use super::*;
use reqwest::StatusCode;

mod fixture;
pub(crate) use fixture::prepare_generation_schema;

pub(super) mod mongo {
    mod authority_log_overlap;
    mod default_stack;
    pub(in crate::startup::recovery) mod inventory_stub;

    use super::fixture::historical_sandbox;
    use super::fixture::startup_binding_checkpoint::StartupBindingCheckpoint;
    pub(in crate::startup::recovery) use super::fixture::Fixture;
    use super::*;
    use cma_service_migrations::atomic_lifecycle;
    use dependency::profile;
    pub(in crate::startup::recovery) use crate::dependency_test_support::child_listener::ChildListener;
    use mongodb::{bson::Document, Client};

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn startup_refuses_undrained_numbered_revive_without_predecessor_evidence() {
        let fixture = Fixture::start(0, false).await;
        let sandboxes = fixture.db.collection::<Document>("sandboxes");
        let mut row = historical_sandbox(0);
        row.insert("status", "reviving");
        row.get_document_mut("record")
            .unwrap()
            .insert("status", "reviving");
        row.insert(
            "op_lease",
            doc! {"op_id":"fixture-revive", "op_kind":"revive_sandbox", "op_fence":2_i64},
        );
        let id = row.get_str("_id").unwrap().to_owned();
        sandboxes.insert_one(&row).await.unwrap();
        let error = dependency::verify_lifecycle_schema(&fixture.db)
            .await
            .unwrap_err();
        assert!(error.contains("Numbered Revive drain required"));
        assert!(error.contains(&id));
        assert_eq!(
            sandboxes.find_one(doc! {"_id": &id}).await.unwrap(),
            Some(row)
        );
        // Simulate the old worker completing the in-flight operation.
        sandboxes
            .update_one(
                doc! {"_id": &id},
                doc! {"$set":{"status":"paused", "record.status":"paused"}},
            )
            .await
            .unwrap();
        dependency::verify_lifecycle_schema(&fixture.db)
            .await
            .unwrap();
        fixture.cleanup().await;
    }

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

    #[test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    fn readyz_50k_reaches_200_while_reconciliation_is_held() {
        run_on_readiness_test_stack(|| async {
            if std::env::var_os("CMA_E1_PROCESS_CHILD").is_some() {
                super::run_fixture_process().await;
                return;
            }
            readyz_while_reconciliation_is_held(50_000).await;
        });
    }

    #[test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    fn readyz_128_reaches_200_while_reconciliation_is_held() {
        run_on_readiness_test_stack(|| readyz_while_reconciliation_is_held(128));
    }

    fn run_on_readiness_test_stack<F>(body: impl FnOnce() -> F + Send + 'static)
    where
        F: std::future::Future<Output = ()>,
    {
        // Keep the in-process fixture stack local to libtest. A separately launched
        // production executable starts with its own runtime and default stack.
        std::thread::Builder::new()
            .name("e1-readiness-fixture".into())
            .stack_size(32 * 1024 * 1024)
            .spawn(move || {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap()
                    .block_on(body());
            })
            .unwrap()
            .join()
            .unwrap();
    }

    async fn readyz_while_reconciliation_is_held(count: u32) {
        // The fresh fixture's sole registered member establishes placement revision 1.
        const INITIAL_PLACEMENT_REVISION: u64 = 1;
        authority_log_overlap::check().await;
        let fixture = Fixture::start(count, false).await;
        fixture.seed_migrated_runtime_routes(count).await;
        let before = fixture
            .db
            .collection::<Document>("sandboxes")
            .find_one(doc! {"_id":"sbx_fixture_00000"})
            .await
            .unwrap()
            .unwrap();
        let canonical = historical_sandbox(0);
        assert_eq!(before.get("revision"), canonical.get("revision"));
        assert_eq!(before.get("record"), canonical.get("record"));
        fixture.db.run_command(doc! {"profile":2}).await.unwrap();
        let (release, held) = watch::channel(false);
        let (inventory_seen, mut observed) = watch::channel(inventory_stub::Stage::Waiting);
        let inventory = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let inventory_addr = inventory.local_addr().unwrap();
        let mut authority_log = profile::AuthorityLog::enable(&fixture.db).await;
        let surface = tokio::spawn(inventory_stub::serve(
            inventory,
            held,
            inventory_seen,
            fixture.db.clone(),
        ));
        let reservation = ChildListener::reserve(std::net::Ipv4Addr::LOCALHOST.into());
        let bind = reservation.address.to_string();
        let origin = format!("http://{bind}");
        let launched = profile::clock(&fixture.db).await;
        let started = Instant::now();
        let mut process =
            fixture.launch_readiness_sample(&bind, &inventory_addr.to_string(), "isolated");
        let http = http();
        // Provider discovery gates membership. Warm Pool v2 does not inventory
        // the Sandbox fleet, and its template publisher runs after admission.
        timeout(
            Duration::from_secs(35),
            observed.wait_for(|stage| *stage == inventory_stub::Stage::Discovery),
        )
        .await
        .expect("runtime discovery must begin")
        .expect("runtime discovery listener stopped");
        StartupBindingCheckpoint::assert_empty(&fixture.db).await;
        authority_log.check_control(&fixture.db, &fixture.uri).await;
        profile::mark_inventory(&fixture.db, false).await.unwrap();
        let releasing = Instant::now();
        release.send_replace(true);
        // The first scoped page can complete before the first HTTP poll.
        // Read Mongo's bounded command log while the workers are starting.
        let authority = tokio::spawn(async move {
            let observed = timeout(Duration::from_secs(10), async {
                while !authority_log.saw_released_page().await? {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                Ok::<Duration, &'static str>(releasing.elapsed())
            })
            .await;
            authority_log.restore().await;
            observed
                .expect("reconciliation reads authority after provider discovery")
                .expect("reconciliation authority ordering")
        });
        let first = until_ready(&http, &origin, "/readyz", &mut process, started).await;
        println!("readyz_gate_sample elapsed_us={}", first.as_micros());
        let first_response = profile::clock(&fixture.db).await;
        let ready = until_ready(&http, &origin, "/ready", &mut process, started).await;
        profile::assert_no_startup_ddl(&fixture.db, launched, first_response).await;
        profile::assert_no_historical_scan(&fixture.db, launched, first_response).await;
        let template_pending = observed.wait_for(|stage| *stage == inventory_stub::Stage::Template);
        if timeout(Duration::from_secs(35), template_pending)
            .await
            .expect("warm pool template publication must start")
            .is_err()
        {
            panic!(
                "provider stopped before template publication: {:?}",
                surface.await
            );
        }
        for path in ["/readyz", "/ready"] {
            let response = http.get(format!("{origin}{path}")).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
        }
        profile::assert_self_owned_sandbox_detail(
            &fixture.db,
            &http,
            &format!("{origin}/api/v1/sandboxes/sbx_fixture_00000"),
            "fixture-owner",
        )
        .await;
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
        let checkpoint =
            StartupBindingCheckpoint::capture(&fixture.db, &origin, INITIAL_PLACEMENT_REVISION)
                .await;
        let elapsed = authority.await.expect("authority log observer");
        timeout_at(
            Clock::from_std(releasing) + Duration::from_secs(30),
            async {
                while !checkpoint.has_advanced().await {
                    assert!(
                        process.try_wait().unwrap().is_none(),
                        "production cma exited before committing the startup binding checkpoint"
                    );
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            },
        )
        .await
        .expect("reconciliation commits the startup binding checkpoint after release");
        println!("readyz_startup_binding_checkpoint_advanced");
        let authority_read = profile::clock(&fixture.db).await;
        profile::assert_no_startup_ddl(&fixture.db, launched, authority_read).await;
        println!("readyz_ddl_absent_through_authority_read");
        println!(
            "readyz_authority_observed_after_release_us={}",
            elapsed.as_micros()
        );
        println!(
            "records={count} process_pid={} readyz_http_200_ms={} ready_http_200_ms={}",
            process.id().unwrap(),
            first.as_millis(),
            ready.as_millis()
        );
        assert!(
            process.try_wait().unwrap().is_none(),
            "production cma exited before shutdown"
        );
        println!("readyz_production_child_alive_before_shutdown");
        process.kill().await.unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt as _;

            assert_eq!(
                process.wait().await.unwrap().signal(),
                Some(libc::SIGKILL),
                "production cma must exit from the fixture's kill"
            );
        }
        surface.abort();
        assert!(surface.await.unwrap_err().is_cancelled());
        fixture.cleanup().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn missing_index_or_membership_refuses_readyz() {
        for (missing_index, drifted_index) in [(true, false), (true, true), (false, false)] {
            let fixture = Fixture::start(0, false).await;
            let expected_error = if missing_index {
                let debts = fixture
                    .db
                    .collection::<Document>(atomic_lifecycle::OUTBOX_DEBTS);
                debts.drop_index("debt_key_1").await.unwrap();
                if drifted_index {
                    // The same name and key must not qualify a nonunique replacement.
                    debts
                        .create_index(
                            mongodb::IndexModel::builder()
                                .keys(doc! {"debt_key": 1})
                                .build(),
                        )
                        .await
                        .unwrap();
                    "Lifecycle migration or index verification failed"
                } else {
                    "Required lifecycle indexes are missing"
                }
            } else {
                fixture
                    .db
                    .run_command(doc! {"collMod":"cma_agent_manager_members","validator":{"_id":{"$exists":false}}})
                    .await
                    .unwrap();
                "Agent Manager membership registration failed"
            };
            assert_startup_refused(&fixture, expected_error).await;
            fixture.cleanup().await;
        }
        let fixture = Fixture::start(0, false).await;
        fixture
            .db
            .collection::<Document>("request_rate_limits")
            .drop_index("expires_at_1")
            .await
            .unwrap();
        assert_startup_refused(&fixture, "Agent Manager startup schema is incomplete").await;
        let schema = crate::store::migrations::startup_schema::verify_accounts;
        let runtime = Client::with_uri_str(&fixture.uri)
            .await
            .unwrap()
            .database(fixture.db.name());
        assert_eq!(
            schema(&runtime).await,
            Err("Agent Manager startup account indexes are incomplete")
        );
        fixture
            .db
            .collection::<Document>("request_rate_limits")
            .create_index(
                mongodb::IndexModel::builder()
                    .keys(doc! {"expires_at":1})
                    .build(),
            )
            .await
            .unwrap();
        assert!(schema(&runtime).await.is_err());
        assert_startup_refused(&fixture, "Agent Manager startup schema verification failed").await;
        fixture.cleanup().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn unresolved_legacy_provider_refuses_native_cutover() {
        let fixture = Fixture::start(1, false).await;
        assert_startup_refused(
            &fixture,
            "a retained Sandbox has no durable provider choice",
        )
        .await;
        fixture.cleanup().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn provider_choice_survives_restart_and_respects_the_retained_generation() {
        use crate::store::runtime_routing::MongoRuntimeRouting;
        use layer3_adapter::hosted::RuntimeRoutingStore;

        let fixture = Fixture::start(0, false).await;
        let legacy_cutover =
            MongoRuntimeRouting::open_prepared(&fixture.db, "legacy-cutover", false)
                .await
                .unwrap();
        let native = MongoRuntimeRouting::open(&fixture.db, "fixture", true)
            .await
            .unwrap();
        let mut retained = historical_sandbox(0);
        retained.insert("runtime_version", "fixture-version");
        let record = retained.get_document_mut("record").unwrap();
        record.insert(
            "runtime",
            doc! {
                "runtime_id": "fixture-legacy-runtime", "runtime_version": "fixture-version",
                "bound_at": "2020-01-01T00:00:00Z",
            },
        );
        fixture
            .db
            .collection::<Document>("sandboxes")
            .insert_one(retained)
            .await
            .unwrap();

        let id = "sbx_fixture_00000";
        assert_eq!(native.preview(id, 1, true).await.unwrap(), Some(false));
        assert_eq!(native.preview(id, 2, true).await.unwrap(), Some(true));
        assert!(!native.select(id, 1, true).await.unwrap());
        assert!(native.select(id, 2, true).await.unwrap());
        let legacy = MongoRuntimeRouting::open(&fixture.db, "fixture", false)
            .await
            .unwrap();
        assert!(!legacy.select(id, 1, true).await.unwrap());
        assert!(legacy.select(id, 2, false).await.unwrap());
        assert!(!legacy.select(id, 3, false).await.unwrap());
        let unknown = historical_sandbox(4);
        fixture
            .db
            .collection::<Document>("sandboxes")
            .insert_one(unknown)
            .await
            .unwrap();
        assert!(!legacy_cutover
            .select("sbx_fixture_00004", 1, true)
            .await
            .unwrap());
        fixture.cleanup().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set with failpoints"]
    async fn provider_route_inserts_follow_concurrent_generation_adoption() {
        for background in [false, true] {
            let fixture = Fixture::start(0, false).await;
            fixture.verify_route_source_fence(background).await;
            fixture.cleanup().await;
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set with failpoints"]
    async fn concurrently_inserted_routing_marker_requires_exact_identity() {
        use crate::store::runtime_routing::MongoRuntimeRouting;
        use mongodb::bson::Bson;
        let prepare_routing = MongoRuntimeRouting::prepare_native_cutover;
        for schema in [Bson::Int64(1), Bson::Int32(1)] {
            let fixture = Fixture::start(0, false).await;
            fixture
                .db
                .collection::<Document>("runtime_backend_routes")
                .delete_one(doc! {"_id":"provider-routing-initialized:fixture"})
                .await
                .unwrap();
            let expected = matches!(schema, Bson::Int32(_))
                .then_some("invalid provider routing migration receipt");
            let open = fixture
                .pause_update("runtime_backend_routes", |actor| async move {
                    prepare_routing(&actor, "fixture").await
                })
                .await;
            fixture.insert_marker(schema).await;
            assert_eq!(open.await.unwrap().err().as_deref(), expected);
            fixture.cleanup().await;
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn malformed_migration_receipt_refuses_readyz() {
        let fixture = Fixture::start(0, false).await;
        fixture.verify_receipt_types().await;
        fixture
            .db
            .collection::<Document>(atomic_lifecycle::LEDGER)
            .update_one(
                doc! {"_id": format!("completed:{}", atomic_lifecycle::MIGRATION_ID)},
                doc! {"$set": {"schema": [1]}},
            )
            .await
            .unwrap();
        assert_startup_refused(&fixture, "Invalid lifecycle migration completion").await;
        fixture
            .db
            .collection::<Document>(atomic_lifecycle::LEDGER)
            .delete_one(doc! {"_id": format!("completed:{}", atomic_lifecycle::MIGRATION_ID)})
            .await
            .unwrap();
        assert_startup_refused(&fixture, "Lifecycle migration completion is missing").await;
        fixture.cleanup().await;

        let fixture = Fixture::start(0, false).await;
        let startup_schema = crate::store::migrations::startup_schema::ID;
        let ledger = fixture.db.collection::<Document>(atomic_lifecycle::LEDGER);
        let completion = doc! {"_id":format!("completed:{startup_schema}")};
        ledger
            .update_one(completion.clone(), doc! {"$inc":{"fence":1_i64}})
            .await
            .unwrap();
        assert_startup_refused(&fixture, "Agent Manager startup schema attempt is invalid").await;
        fixture.assert_cli_refuses_mismatched_receipt().await;
        fixture
            .db
            .collection::<Document>(atomic_lifecycle::LEDGER)
            .delete_one(doc! {"_id": format!("completed:{startup_schema}")})
            .await
            .unwrap();
        assert_startup_refused(
            &fixture,
            "Agent Manager startup schema completion is missing",
        )
        .await;
        fixture.cleanup().await;
    }

    async fn assert_startup_refused(fixture: &Fixture, expected_error: &str) {
        let (address, surface) = mongo_regressions::provider().await;
        let reservation = ChildListener::reserve(std::net::Ipv4Addr::LOCALHOST.into());
        let bind = reservation.address.to_string();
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
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set with failpoints"]
    async fn delayed_schema_read_recovers_in_the_same_process() {
        let fixture = Fixture::start(0, false).await;
        let (provider, surface) = mongo_regressions::provider().await;
        for (command, collection, failure) in [
            (
                "find",
                atomic_lifecycle::LEDGER,
                doc! {"blockConnection":true,"blockTimeMS":5_000},
            ),
            ("find", atomic_lifecycle::LEDGER, doc! {"errorCode":50}),
            ("listIndexes", "request_rate_limits", doc! {"errorCode":50}),
            ("listIndexes", "sandbox_usage_events", doc! {"errorCode":50}),
        ] {
            let namespace = format!("{}.{collection}", fixture.db.name());
            let mut fault =
                doc! {"failCommands":[command],"appName":profile::APP,"namespace":&namespace};
            fault.extend(failure);
            let reservation = ChildListener::reserve(std::net::Ipv4Addr::LOCALHOST.into());
            let bind = reservation.address.to_string();
            verify_schema_retry(
                &fixture.db,
                &bind,
                http(),
                fault,
                fixture.output_dir(),
                || fixture.command(&bind, &provider.to_string(), "isolated"),
            )
            .await;
        }
        surface.abort();
        fixture.cleanup().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set with failpoints"]
    async fn routing_prerequisites_recover_in_the_same_process() {
        let (provider, surface) = mongo_regressions::provider().await;
        let fixture = Fixture::start(0, false).await;
        let reservation = ChildListener::reserve(std::net::Ipv4Addr::LOCALHOST.into());
        let bind = reservation.address.to_string();
        let routes = fixture.db.collection::<Document>("runtime_backend_routes");
        let key = doc! {"_id":"provider-routing-initialized:fixture"};
        let before = routes.find_one(key.clone()).await.unwrap().unwrap();
        let fault = doc! {
            "failCommands": ["find"], "appName": profile::APP,
            "namespace": format!("{}.runtime_backend_routes", fixture.db.name()),
            "blockConnection": true, "blockTimeMS": 250, "errorCode": 50,
        };
        verify_schema_retry(
            &fixture.db,
            &bind,
            http(),
            fault,
            fixture.output_dir(),
            || fixture.command(&bind, &provider.to_string(), "isolated"),
        )
        .await;
        assert_eq!(routes.find_one(key).await.unwrap(), Some(before));
        fixture.cleanup().await;
        surface.abort();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set with failpoints"]
    async fn interrupted_markerless_cutover_resumes_before_startup() {
        use crate::store::runtime_routing::MongoRuntimeRouting;

        let (provider, surface) = mongo_regressions::provider().await;
        // Cross the cutover batch boundary to force a cursor read after find.
        for (operation, count) in [
            ("getMore", MongoRuntimeRouting::CUTOVER_BATCH + 1),
            ("update", 1),
        ] {
            let fixture = Fixture::start(count, false).await;
            fixture.seed_migrated_runtime_routes(count).await;
            let routes = fixture.db.collection::<Document>("runtime_backend_routes");
            let marker = doc! {"_id":"provider-routing-initialized:fixture"};
            routes.delete_one(marker.clone()).await.unwrap();
            let sandboxes = fixture.db.collection::<Document>("sandboxes");
            let damaged = doc! {"_id":"sbx_fixture_00000"};
            if operation == "update" {
                sandboxes
                    .update_one(
                        damaged.clone(),
                        doc! {"$set": {"record.limits.max_workspaces":0}},
                    )
                    .await
                    .unwrap();
            }
            let admin = fixture.db.client().database("admin");
            let armed = admin
                .run_command(doc! {
                    "configureFailPoint":"failCommand", "mode":{"times":1}, "data":{
                        "failCommands":[operation], "appName":"fixture-routing-migrator",
                        "errorCode":50,
                        "namespace":format!("{}.sandboxes", fixture.db.name()),
                    },
                })
                .await
                .unwrap();
            let result =
                MongoRuntimeRouting::prepare_native_cutover(&fixture.migration_db, "fixture").await;
            require_migration_fault(&admin, &armed, operation).await;
            assert!(result.is_err(), "{operation} must interrupt the cutover");
            assert!(routes.find_one(marker.clone()).await.unwrap().is_none());
            assert_startup_refused(
                &fixture,
                "a retained Sandbox has no durable provider choice",
            )
            .await;
            MongoRuntimeRouting::prepare_native_cutover(&fixture.migration_db, "fixture")
                .await
                .unwrap();
            let reservation = ChildListener::reserve(std::net::Ipv4Addr::LOCALHOST.into());
            let bind = reservation.address.to_string();
            let mut process = fixture.launch(&bind, &provider.to_string(), "isolated");
            let origin = format!("http://{bind}");
            let started = Instant::now();
            for path in ["/ready", "/readyz"] {
                until_ready(&http(), &origin, path, &mut process, started).await;
            }
            process.kill().await.unwrap();
            assert!(routes.find_one(marker).await.unwrap().is_some());
            let row = sandboxes.find_one(damaged).await.unwrap().unwrap();
            assert_eq!(
                row.contains_key("retained_sandbox_quarantine"),
                operation == "update"
            );
            fixture.cleanup().await;
        }
        surface.abort();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set with failpoints"]
    async fn confirmed_ambiguous_marker_preserves_terminal_startup_refusal() {
        let fixture = Fixture::start(0, false).await;
        fixture.verify_cli_migration_effects().await;
        let completion = format!("completed:{}", atomic_lifecycle::MIGRATION_ID);
        fixture
            .db
            .collection::<Document>("runtime_backend_routes")
            .delete_one(doc! {"_id":"provider-routing-initialized:fixture"})
            .await
            .unwrap();
        fixture.db.run_command(doc! {"profile":2}).await.unwrap();
        let admin = fixture.db.client().database("admin");
        let armed = admin.run_command(doc! {
            "configureFailPoint":"failCommand", "mode":{"times":1}, "data":{
                "failCommands":["update"], "appName":"fixture-routing-migrator",
                "namespace":format!("{}.runtime_backend_routes", fixture.db.name()),
                "writeConcernError":{"code":64,"codeName":"WriteConcernFailed","errmsg":"fixture"},
            },
        }).await.unwrap();
        crate::store::runtime_routing::MongoRuntimeRouting::prepare_native_cutover(
            &fixture.migration_db,
            "fixture",
        )
        .await
        .unwrap();
        fixture
            .db
            .collection::<Document>(atomic_lifecycle::LEDGER)
            .update_one(doc! {"_id": &completion}, doc! {"$set": {"schema": [1]}})
            .await
            .unwrap();
        assert_startup_refused(&fixture, "Invalid lifecycle migration completion").await;
        require_migration_fault(&admin, &armed, "marker update").await;
        assert!(fixture
            .db
            .collection::<Document>("runtime_backend_routes")
            .find_one(doc! {"_id":"provider-routing-initialized:fixture"})
            .await
            .unwrap()
            .is_some());
        assert_eq!(fixture.db.collection::<Document>("system.profile").count_documents(doc! {
            "appName":profile::APP, "command.find":atomic_lifecycle::LEDGER, "command.filter._id":completion,
        }).await.unwrap(), 1);
        fixture.cleanup().await;
    }

    async fn require_migration_fault(admin: &mongodb::Database, armed: &Document, operation: &str) {
        let count = armed
            .get_i64("count")
            .or_else(|_| armed.get_i32("count").map(i64::from))
            .unwrap();
        admin.run_command(doc! {"waitForFailPoint":"failCommand", "timesEntered":count + 1, "maxTimeMS":2_000})
            .await.unwrap_or_else(|error| panic!("migration did not reach {operation}: {error}"));
    }

    pub(in crate::startup::recovery) async fn until_ready(
        http: &reqwest::Client,
        origin: &str,
        path: &str,
        child: &mut tokio::process::Child,
        started: Instant,
    ) -> Duration {
        until_ready_with_budget(http, origin, path, child, started, Duration::from_secs(2)).await
    }

    pub(super) async fn until_ready_with_budget(
        http: &reqwest::Client,
        origin: &str,
        path: &str,
        child: &mut tokio::process::Child,
        started: Instant,
        budget: Duration,
    ) -> Duration {
        timeout_at(Clock::from_std(started) + budget, async {
            use tokio::io::AsyncReadExt as _;

            loop {
                if let Some(status) = child.try_wait().unwrap() {
                    let mut stderr = Vec::new();
                    if let Some(stream) = child.stderr.as_mut() {
                        stream.read_to_end(&mut stderr).await.unwrap();
                    }
                    panic!(
                        "execution process exited before readiness ({status}): {}",
                        String::from_utf8_lossy(&stderr)
                    );
                }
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
        .unwrap_or_else(|_| {
            panic!("fresh execution process must publish readiness within {budget:?}")
        })
    }

    pub(in crate::startup::recovery) fn http() -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(300))
            .build()
            .unwrap()
    }
}

pub(super) async fn verify_shard_membership(
    fixture: &fixture::Fixture,
    bind: &str,
    authority: &str,
    replicas: &str,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let inventory = listener.local_addr().unwrap();
    let (entered, observed) = watch::channel(false);
    let stub = Router::new()
        .route(
            "/inventory-held",
            get(move || {
                let mut observed = observed.clone();
                async move {
                    observed.wait_for(|held| *held).await.unwrap();
                    axum::http::StatusCode::NO_CONTENT
                }
            }),
        )
        .fallback(move |path: axum::extract::OriginalUri| {
            let entered = entered.clone();
            async move {
                assert_eq!(path.path(), "/version");
                entered.send_replace(true);
                std::future::pending::<axum::http::StatusCode>().await
            }
        });
    let provider = tokio::spawn(async move { axum::serve(listener, stub).await.unwrap() });
    let mut command = fixture.command(bind, &inventory.to_string(), authority);
    command
        .env("CMA_E1_PROCESS_CHILD", "shard-membership")
        .env(
            "CMA_E1_INVENTORY_PROBE",
            format!("http://{inventory}/inventory-held"),
        )
        .env("CHRONO_AGENT_MANAGER_REPLICAS_ENABLED", replicas);
    let output = tokio::time::timeout(Duration::from_secs(35), command.output())
        .await
        .expect("shard membership check exceeded its deadline")
        .unwrap();
    assert!(
        output.status.success(),
        "shard membership with replicas={replicas}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    provider.abort();
    assert!(provider.await.unwrap_err().is_cancelled());
}

async fn run_fixture_process() {
    if std::env::var_os("CMA_E1_TRACE_SCHEMA_RETRY").is_some() {
        tracing_subscriber::fmt()
            .with_writer(std::io::stderr)
            .with_ansi(false)
            .try_init()
            .unwrap();
    }
    if std::env::var("CMA_E1_PROCESS_CHILD").as_deref() != Ok("shard-membership") {
        crate::startup::serve().await.unwrap();
        return;
    }
    let StartupConfig::Execution(config) = StartupConfig::from_env().unwrap() else {
        panic!("fixture requires the execution composition");
    };
    let StartupComposition::Execution(mut composition) = StartupComposition::build(
        &config,
        #[cfg(feature = "qualification-hooks")]
        None,
    )
    .await
    .unwrap() else {
        panic!("fixture requires the execution generation");
    };
    let manager = composition.agent_manager.clone();
    let router = composition.shard_router.clone();
    let initial = router
        .snapshot(tokio::time::Instant::now())
        .map(|view| view.valid_until());
    assert_eq!(initial.is_some(), manager.is_none());
    if let Some(manager) = &manager {
        manager.activate().await.unwrap();
    }
    let mut shutdown = ShutdownCoordinator::new();
    let membership = async {
        let probe = std::env::var("CMA_E1_INVENTORY_PROBE").unwrap();
        let response = timeout(Duration::from_secs(5), reqwest::get(probe))
            .await
            .expect("provider verification must start")
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        if let Some(initial_deadline) = initial {
            tokio::time::sleep_until(initial_deadline).await;
            assert!(router.snapshot(tokio::time::Instant::now()).is_some());
        } else {
            tokio::time::timeout(Duration::from_secs(5), async {
                while router.snapshot(tokio::time::Instant::now()).is_none() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("the generation must publish distributed placement");
        }
    };
    tokio::select! {
        () = membership => (),
        result = composition.initialize_provider(&mut shutdown) => panic!("provider verification must remain held: {result:?}"),
    }
    super::withdraw_fixture_placement(router.clone());
    assert!(router.snapshot(tokio::time::Instant::now()).is_none());
    assert_eq!(shutdown.drain().await, 0);
    assert!(router.snapshot(tokio::time::Instant::now()).is_none());
}
