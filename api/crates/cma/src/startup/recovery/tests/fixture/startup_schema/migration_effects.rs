use super::*;

impl Fixture {
    pub(in crate::startup::recovery) async fn verify_cli_migration_effects(&self) {
        let Some(binary) = std::env::var_os("CMA_E1_PRODUCTION_BIN") else {
            return;
        };
        let app = format!("{}-migration-effects", self.db.name());
        let mut uri = self.migration_uri.clone();
        let options: Vec<_> = uri
            .query_pairs()
            .into_owned()
            .filter(|(key, _)| !key.eq_ignore_ascii_case("appName"))
            .collect();
        uri.query_pairs_mut()
            .clear()
            .extend_pairs(options)
            .append_pair("appName", &app);
        let checksum = startup_schema::fixture_checksum(&self.db).await.unwrap();
        let image = format!(
            "ghcr.io/fixture/cma-agent-manager@sha256:{}",
            "a".repeat(64)
        );
        let apply = || {
            let mut cli = command(&binary, &self.db, Some(uri.as_str()), true);
            cli.args(["--migration-apply", startup_schema::ID, &checksum, &image]);
            cli
        };
        let status = || {
            let mut cli = command(&binary, &self.db, Some(uri.as_str()), true);
            cli.args(["--migration-status", startup_schema::ID]);
            cli
        };
        verify_capacity_retry(&self.db, &app, &apply, &status).await;
        verify_reclamation_retry(&self.db, &apply, &status).await;
        for competing in [false, true] {
            let mut reconcile = command(&binary, &self.db, Some(self.operator_uri.as_str()), true);
            verify_uncertain_route(&self.db, &app, &apply, &status, &mut reconcile, competing)
                .await;
        }
    }
}

async fn verify_capacity_retry(
    db: &Database,
    app: &str,
    apply: &impl Fn() -> tokio::process::Command,
    status: &impl Fn() -> tokio::process::Command,
) {
    let marker = doc! {"_id":"provider-routing-initialized:fixture"};
    let routes = db.collection::<Document>("runtime_backend_routes");
    assert_eq!(
        routes
            .delete_one(marker.clone())
            .await
            .unwrap()
            .deleted_count,
        1
    );
    let capacity = doc! {"_id":{"scope":"registration_capacity"}};
    let admissions = db.collection::<Document>("sandbox_admissions");
    assert_eq!(
        admissions
            .delete_one(capacity.clone())
            .await
            .unwrap()
            .deleted_count,
        1
    );
    db.client()
        .database("admin")
        .run_command(doc! {
            "configureFailPoint":"failCommand", "mode":{"times":1},
            "data":{
                "failCommands":["find"], "namespace":format!("{}.sandbox_admissions", db.name()),
                "appName":app, "errorCode":2,
            }
        })
        .await
        .unwrap();
    assert_prewrite_refusal(&mut apply(), &mut status()).await;
    // The native marker proves apply reached deployment preparation before failing.
    assert!(routes.find_one(marker).await.unwrap().is_some());
    assert!(admissions
        .find_one(capacity.clone())
        .await
        .unwrap()
        .is_none());
    let outcome: serde_json::Value = run(&mut apply()).await;
    assert_eq!(outcome["outcome"], "prepared");
    assert!(admissions.find_one(capacity).await.unwrap().is_some());
}

async fn verify_reclamation_retry(
    db: &Database,
    apply: &impl Fn() -> tokio::process::Command,
    status: &impl Fn() -> tokio::process::Command,
) {
    let keys = [
        ("CHRONO_DOCUMENT_RECLAIM_ENABLED", "true"),
        ("CHRONO_DOCUMENT_OBJECT_DELETION_ENABLED", "true"),
        ("CHRONO_DOCUMENT_BUCKET", "cma-document-fixture"),
        (
            "CHRONO_DOCUMENT_PLATFORM_BASE_URL",
            "https://storage.example.test",
        ),
        ("CHRONO_STORAGE_CLIENT_ID", "fixture"),
        ("CHRONO_STORAGE_CLIENT_SECRET", "fixture"),
    ];
    let config = crate::config::DocumentStorageConfig::from_lookup(&mut |key| {
        Ok(keys
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| (*value).into()))
    })
    .unwrap()
    .unwrap();
    let namespace = crate::document_storage::namespace_sha256(&config).unwrap();
    let quota = db.collection::<Document>(crate::document_artifacts::QUOTA_COLLECTION);
    let id = doc! {"_id":"activation"};
    assert!(quota.find_one(id.clone()).await.unwrap().is_none());
    assert_prewrite_refusal(apply().envs(keys), status().envs(keys)).await;
    quota
        .insert_one(doc! {
            "_id":"activation", "document_schema_version":1_i64, "kind":"activation",
            "phase":"ready", "activation_id":uuid::Uuid::new_v4().to_string(),
            "inventory_sha256":"a".repeat(64), "baseline_rows":0_i64, "next_row":0_i64,
            "storage_namespace_sha256":"b".repeat(64),
            "storage_namespace_bound_at":mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    assert_prewrite_refusal(apply().envs(keys), status().envs(keys)).await;
    quota
        .update_one(
            id.clone(),
            doc! {"$set":{"storage_namespace_sha256":namespace}},
        )
        .await
        .unwrap();
    let outcome: serde_json::Value = run(apply().envs(keys)).await;
    assert_eq!(outcome["outcome"], "prepared");
    assert!(quota
        .find_one(id.clone())
        .await
        .unwrap()
        .unwrap()
        .get_bool("source_generations")
        .unwrap());
    assert_eq!(quota.delete_one(id).await.unwrap().deleted_count, 1);
}

async fn assert_prewrite_refusal(
    apply: &mut tokio::process::Command,
    status: &mut tokio::process::Command,
) {
    let outcome = apply.output().await.unwrap();
    assert!(!outcome.status.success());
    assert!(
        String::from_utf8_lossy(&outcome.stderr).contains("startup migration prerequisite failed")
    );
    let status: serde_json::Value = run(status).await;
    assert_eq!(status["completed"], true);
    assert_eq!(status["deployment_prepared"], false);
    assert_eq!(status["latest_attempt"]["outcome"], "failed");
    assert!(status["pending_effect"].is_null());
}

async fn verify_uncertain_route(
    db: &Database,
    app: &str,
    apply: &impl Fn() -> tokio::process::Command,
    status: &impl Fn() -> tokio::process::Command,
    reconcile: &mut tokio::process::Command,
    competing: bool,
) {
    const GUARD_HOLD: &str = "hangDuringBatchUpdate";
    let source = retained_runtime_sandbox();
    let id = source.get_str("_id").unwrap();
    let sandboxes = db.collection::<Document>("sandboxes");
    sandboxes.insert_one(&source).await.unwrap();
    let routes = db.collection::<Document>("runtime_backend_routes");
    let marker = doc! {"_id":"provider-routing-initialized:fixture"};
    assert_eq!(
        routes
            .delete_one(marker.clone())
            .await
            .unwrap()
            .deleted_count,
        1
    );
    let key = layer3_adapter::provider_request_digest(&("fixture", id, 1_u64)).unwrap();
    let route = doc! {"_id": &key};
    assert!(routes.find_one(route.clone()).await.unwrap().is_none());

    db.run_command(doc! {"profile":2}).await.unwrap();
    let admin = db.client().database("admin");
    let before_snapshot = if competing {
        // The first collectionless transaction read belongs to ledger claim.
        // The second occurs after the migrator's absent route lookup.
        Some(
            admin
                .run_command(doc! {
                    "configureFailPoint":"failCommand", "mode":{"skip":1},
                    "data":{
                        "failCommands":["aggregate"], "appName":app,
                        "blockConnection":true, "blockTimeMS":5_000,
                    }
                })
                .await
                .unwrap(),
        )
    } else {
        None
    };
    let hold_guard =
        || async {
            admin.run_command(doc! {
            "configureFailPoint":GUARD_HOLD, "mode":"alwaysOn",
            "data":{"nss":format!("{}.sandboxes", db.name()), "shouldCheckForInterrupt":true},
        }).await.unwrap()
        };
    let hold = if before_snapshot.is_none() {
        Some(hold_guard().await)
    } else {
        None
    };
    let observations = db.collection::<Document>("system.profile");
    let upsert_filter = doc! {
        "appName":app, "command.findAndModify":"runtime_backend_routes",
        "command.query._id":&key,
    };
    let prior_upserts = observations
        .count_documents(upsert_filter.clone())
        .await
        .unwrap();
    let child = apply()
        .kill_on_drop(true)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let hold = if let Some(snapshot) = before_snapshot {
        use crate::store::runtime_routing::MongoRuntimeRouting;
        use layer3_adapter::hosted::RuntimeRoutingStore as _;
        wait_for_injection(&admin, "failCommand", &snapshot).await;
        let routing = MongoRuntimeRouting::open_with_default_pool_holds(
            db,
            "fixture",
            false,
            Default::default(),
        )
        .await
        .unwrap();
        assert!(routing.select(id, 1, false).await.unwrap());
        assert!(routes.find_one(route.clone()).await.unwrap().is_some());
        hold_guard().await
    } else {
        hold.unwrap()
    };
    wait_for_injection(&admin, GUARD_HOLD, &hold).await;
    // Reject each commit before execution while reporting uncertain custody.
    // The next normal commit can record the failed attempt.
    let commit = admin
        .run_command(doc! {
            "configureFailPoint":"failCommand", "mode":{"times":5},
            "data":{
                "failCommands":["commitTransaction"], "appName":app, "errorCode":2,
                "errorLabels":["UnknownTransactionCommitResult"],
            }
        })
        .await
        .unwrap();
    admin
        .run_command(doc! {"configureFailPoint":GUARD_HOLD, "mode":"off"})
        .await
        .unwrap();
    let result = tokio::time::timeout(Duration::from_secs(30), child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    let off = admin
        .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
        .await
        .unwrap();
    assert_eq!(failpoint_count(&off) - failpoint_count(&commit), 5);
    assert!(!result.status.success());
    let observed_route = routes
        .find_one(route.clone())
        .read_concern(mongodb::options::ReadConcern::majority())
        .await
        .unwrap();
    assert_eq!(observed_route.is_some(), competing);
    assert!(routes.find_one(marker).await.unwrap().is_none());
    let report: serde_json::Value = run(&mut status()).await;
    assert_eq!(report["completed"], true);
    assert_eq!(report["deployment_prepared"], false);
    let pending = &report["pending_effect"];
    assert_eq!(pending["pending_label"], "writeRetainedRuntimeRoute");
    assert_eq!(
        pending["pending_command"]["writeRetainedRuntimeRoute"]["route"]["_id"],
        key
    );

    let faulted_process_exited = doc! {"user":"fixture_schema_migrator","db":db.name()};
    admin
        .run_command(doc! {"killAllSessions":[faulted_process_exited]})
        .await
        .unwrap();
    assert!(!apply().output().await.unwrap().status.success());
    assert_eq!(
        observations.count_documents(upsert_filter).await.unwrap(),
        prior_upserts + 1
    );
    let still_pending: serde_json::Value = run(&mut status()).await;
    assert_eq!(&still_pending["pending_effect"], pending);
    let fence = pending["fence"].as_i64().unwrap().to_string();
    let reconciled: serde_json::Value = run(reconcile.args([
        "--migration-reconcile",
        startup_schema::ID,
        pending["holder"].as_str().unwrap(),
        &fence,
        pending["pending_checksum"].as_str().unwrap(),
        "Disposable fixture rejected the commits, ended the migration session and checked durable routing",
    ])).await;
    assert_eq!(reconciled["outcome"], "reconciled");
    let outcome: serde_json::Value = run(&mut apply()).await;
    assert_eq!(outcome["outcome"], "prepared");
    let persisted = routes.find_one(route.clone()).await.unwrap().unwrap();
    assert_eq!(persisted.get_str("backend").unwrap(), "agent-sandbox");
    assert_eq!(persisted.get_i64("generation").unwrap(), 1);
    if let Some(observed_route) = observed_route {
        assert_eq!(persisted, observed_route);
    }
    let stored = sandboxes.find_one(doc! {"_id": id}).await.unwrap().unwrap();
    assert_eq!(stored.get("record"), source.get("record"));
    assert_eq!(stored.get("revision"), source.get("revision"));
    assert_eq!(stored.get_i64("runtime_routing_progress_guard").unwrap(), 1);
    let report: serde_json::Value = run(&mut status()).await;
    assert_eq!(report["deployment_prepared"], true);
    assert!(report["pending_effect"].is_null());
    routes.delete_one(route).await.unwrap();
    sandboxes.delete_one(doc! {"_id":id}).await.unwrap();
}

async fn wait_for_injection(admin: &Database, name: &str, failpoint: &Document) {
    admin
        .run_command(doc! {
            "waitForFailPoint":name, "timesEntered":failpoint_count(failpoint) + 1,
            "maxTimeMS":10_000,
        })
        .await
        .unwrap();
}

fn failpoint_count(reply: &Document) -> i64 {
    reply
        .get_i64("count")
        .or_else(|_| reply.get_i32("count").map(i64::from))
        .unwrap()
}
