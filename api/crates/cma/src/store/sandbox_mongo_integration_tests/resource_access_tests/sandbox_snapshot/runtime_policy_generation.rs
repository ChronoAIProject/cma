use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable loopback replica set"]
async fn mongo_membership_expiry_rebuilds_the_am_generation_with_the_original_policy_cell() {
    tokio::task::LocalSet::new()
        .run_until(exercise_generation_recovery())
        .await;
}

async fn exercise_generation_recovery() {
    use layer2_core::runtime_switches::{ChangeCommand, ReasonCode, RuntimeSwitchService};
    let (client, name) = database("runtime_switch_generation").await;
    let db = client.database(&name);
    let test_uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB required");
    crate::startup::prepare_generation_schema(&db, &test_uri, false, false).await;
    while schema::apply_next(&db).await.unwrap() {}
    let store = Arc::new(MongoRuntimeSwitchStore::connect(db.clone()).await.unwrap());
    let epoch = Uuid::new_v4();
    let operator = Caller::new(
        SubjectId::new("fixture-operator"),
        Authorization::new([Capability::ConfigurePlatform]),
    );
    let mut values = RegistryV1::defaults(Scope::AgentManager);
    values.insert(RuntimeSwitchKey::SilentSignIn, true);
    let seed = SeedPlan::dry_run(&[values])
        .unwrap()
        .initialize(
            &store,
            ChangeId {
                epoch,
                operation_id: Uuid::new_v4(),
            },
            operator.subject.clone(),
        )
        .await
        .unwrap();

    let provider = listen(Router::new()
        .route("/v1/sandboxes", get(|| async { Json(json!({"items":[]})) }))
        .route("/apis/sandbox.opensandbox.io/v1alpha1/namespaces/{namespace}/batchsandboxes",
            get(|| async { Json(json!({"apiVersion":"sandbox.opensandbox.io/v1alpha1", "kind":"BatchSandboxList", "metadata":{}, "items":[]})) }))
    ).await;
    let kube = kube::Client::try_from(kube::Config::new(provider.origin.parse().unwrap())).unwrap();
    let link = MongoLink::open().await;
    let username = "runtime-policy-manager";
    let password = Uuid::new_v4().simple().to_string();
    db.run_command(crate::store::isolation::replicas::role(&name, true))
        .await
        .unwrap();
    db.run_command(doc! {
        "createUser": username, "pwd": &password,
        "roles": [{"role": "cma_am_runtime", "db": &name}],
    })
    .await
    .unwrap();
    let mut mongo = url::Url::parse(&link.uri).unwrap();
    mongo.set_username(username).unwrap();
    mongo.set_password(Some(&password)).unwrap();
    mongo.query_pairs_mut().append_pair("authSource", &name);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let config = crate::config::configured_fixture(&[
        ("CHRONO_MONGODB_URI", mongo.as_str()),
        ("CHRONO_MONGODB_DATABASE", &name),
        ("CHRONO_SANDBOX_BASE_URL", &provider.origin),
        ("CHRONO_SERVER_PUBLIC_URL", "https://manager.example.test"),
        ("CHRONO_AGENT_MANAGER_REPLICAS_ENABLED", "true"),
        ("CHRONO_AGENT_MANAGER_RELAY_ADDRESS", &origin),
        ("CHRONO_AM_STARTUP_HEALTH_SERVING_ENABLED", "true"),
        ("CHRONO_AGENT_MANAGER_FAILURE_CONTAINMENT_ENABLED", "true"),
        ("CHRONO_RUNTIME_SWITCH_SOURCE", "platform"),
    ])
    .unwrap();
    let cell = config.runtime_policy();
    let server_config = config.clone();
    let task = tokio::task::spawn_local(async move {
        let result = crate::composition::LEGACY_KUBE_FIXTURE
            .scope(
                kube,
                crate::startup::supervise_fixture(&server_config, listener),
            )
            .await;
        assert!(result.is_ok(), "AM recovery supervisor failed: {result:?}");
    });
    let server = task.abort_handle();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let readiness = || http.get(format!("{origin}/ready")).send();
    let exercise = async {
        until(Duration::from_secs(30), async || {
            assert!(!task.is_finished(), "AM exited during initial composition");
            readiness().await.ok().filter(|r| r.status().is_success())
        })
        .await;
        until(Duration::from_secs(8), async || {
            (cell.for_operation(Instant::now()).version() == Some(&seed.version)).then_some(())
        })
        .await;

        link.set_available(false);
        // The readiness monitor first reports dependency loss. The outer
        // generation gate then withdraws the router on membership expiry.
        until(Duration::from_secs(25), async || {
            assert!(
                !task.is_finished(),
                "AM exited while Mongo was disconnected"
            );
            let response = readiness().await.ok()?;
            let status = response.status();
            let body = response.json::<Value>().await.ok()?;
            (status == reqwest::StatusCode::SERVICE_UNAVAILABLE && body["reason"] == "startup")
                .then_some(())
        })
        .await;
        let retained = cell.for_operation(Instant::now());
        assert_eq!(retained.version(), Some(&seed.version));
        assert_eq!(retained.enabled(RuntimeSwitchKey::SilentSignIn), Some(true));

        link.set_available(true);
        until(Duration::from_secs(35), async || {
            assert!(
                !task.is_finished(),
                "AM exited before publishing its replacement generation"
            );
            readiness().await.ok().filter(|r| r.status().is_success())
        })
        .await;
        assert_eq!(
            cell.for_operation(Instant::now()).version(),
            Some(&seed.version)
        );
        assert_eq!(
            cell.for_operation(Instant::now())
                .enabled(RuntimeSwitchKey::SilentSignIn),
            Some(true)
        );

        let writer = RuntimeSwitchService::new(
            store.clone(),
            Arc::new(SnapshotCell::platform(Scope::AgentManager)),
        )
        .with_writes_enabled(true);
        let updated = writer
            .change(
                &operator,
                ChangeCommand {
                    expected_epoch: epoch,
                    expected_revision: seed.version.revision,
                    operation_id: Uuid::new_v4(),
                    set: [(RuntimeSwitchKey::SilentSignIn, false)]
                        .into_iter()
                        .collect(),
                    reset_keys: Vec::new(),
                    reason_code: ReasonCode::Configure,
                    issue_number: None,
                },
            )
            .await
            .unwrap();
        until(Duration::from_secs(10), async || {
            let active = cell.for_operation(Instant::now());
            (active.version() == Some(&updated.version)
                && active.enabled(RuntimeSwitchKey::SilentSignIn) == Some(false))
            .then_some(())
        })
        .await;
        let headers = crate::agent_manager::relay::signed_drain_headers(
            config
                .auth_encryption_key
                .agent_manager_signing_key(&config.deployment_id),
        )
        .unwrap();
        assert_eq!(
            http.post(format!("{origin}{}", crate::agent_manager::relay::DRAIN))
                .headers(headers)
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::NO_CONTENT
        );
    };
    use futures_util::FutureExt as _;
    let outcome = std::panic::AssertUnwindSafe(exercise).catch_unwind().await;
    if outcome.is_err() {
        server.abort();
    }
    let result = tokio::time::timeout(Duration::from_secs(5), task).await;
    db.run_command(doc! {"dropUser": username}).await.unwrap();
    db.run_command(doc! {"dropRole": "cma_am_runtime"})
        .await
        .unwrap();
    db.drop().await.unwrap();
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    result.unwrap().unwrap();
}
