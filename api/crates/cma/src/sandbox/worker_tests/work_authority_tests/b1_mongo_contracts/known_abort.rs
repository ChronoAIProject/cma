use super::*;
use mongodb::bson::Document;

async fn row(fixture: &Fixture) -> Document {
    fixture
        .rows
        .find_one(doc! {"_id": fixture.ctx.resource_id()})
        .await
        .unwrap()
        .unwrap()
}

fn failpoint_count(reply: &Document) -> i64 {
    reply
        .get_i64("count")
        .unwrap_or_else(|_| i64::from(reply.get_i32("count").unwrap()))
}

async fn fail_once(fixture: &Fixture, command: &str) -> i64 {
    fail_command_once(fixture, command, 112, &["TransientTransactionError"]).await
}

async fn fail_command_once(fixture: &Fixture, command: &str, code: i32, labels: &[&str]) -> i64 {
    let reply = fixture
        .client
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 1_i32},
            "data": {
                "failCommands": [command],
                "appName": fixture.rows.namespace().db,
                "errorCode": code,
                "errorLabels": labels,
            },
        })
        .await
        .unwrap();
    failpoint_count(&reply)
}

async fn assert_fault_consumed(fixture: &Fixture, before: i64) {
    let reply = fixture
        .client
        .database("admin")
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert_eq!(failpoint_count(&reply), before + 1);
}

async fn assert_single_row(fixture: &Fixture, expected: &Document) {
    assert_eq!(&row(fixture).await, expected);
    assert_eq!(fixture.rows.count_documents(doc! {}).await.unwrap(), 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn expired_claim_retries_known_abort_once() {
    for command in ["update", "commitTransaction"] {
        let fixture = Fixture::open("CHRONO_TEST_MONGODB_FAILPOINT_URI", ExpiredLease).await;
        let mut expected_row = row(&fixture).await;
        let phases = fixture.store.sandbox_phases("reviving");
        let member = "fixture-owner-b";
        let epoch = fixture.ctx.owner_epoch + 1;
        let before = fail_once(&fixture, command).await;
        let outcome = phases
            .claim_expired_operation(&fixture.ctx, member, epoch)
            .await;
        assert_fault_consumed(&fixture, before).await;
        let Confirmed::Applied(successor) = outcome.unwrap() else {
            panic!("{command} must retry and apply the expired claim");
        };
        let granted_at = successor.lease.lease_until_ms
            - i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).unwrap();
        assert!(granted_at >= fixture.now_ms);
        assert!(granted_at <= phases.server_time_ms().await.unwrap());
        let mut expected = fixture.ctx.clone();
        expected.lease = expected.lease.take_over(member.into(), granted_at).unwrap();
        expected.owner_epoch = epoch;
        assert_eq!(successor, expected);
        assert_eq!(successor.lease.op_fence, fixture.ctx.lease.op_fence + 1);
        assert_eq!(successor.quiescence_key(), fixture.ctx.quiescence_key());
        expected_row.insert("owner_epoch", i64::try_from(epoch).unwrap());
        expected_row.insert(
            "op_lease",
            bson::serialize_to_document(&expected.lease).unwrap(),
        );
        assert_single_row(&fixture, &expected_row).await;
        assert_eq!(
            phases
                .claim_expired_operation(&fixture.ctx, member, epoch)
                .await
                .unwrap(),
            Confirmed::StaleFence
        );
        assert_single_row(&fixture, &expected_row).await;
        fixture.drop_database().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn sandbox_lease_renewal_retries_known_abort_at_original_fence() {
    for command in ["update", "commitTransaction"] {
        let fixture = Fixture::open("CHRONO_TEST_MONGODB_FAILPOINT_URI", ActiveBudget).await;
        let mut expected_row = row(&fixture).await;
        let phases = fixture.store.sandbox_phases("reviving");
        let renewed_at = phases
            .server_time_ms()
            .await
            .unwrap()
            .max(fixture.now_ms + 1);
        let expected = fixture.ctx.lease.renew(renewed_at).unwrap();
        assert!(expected.lease_until_ms > fixture.ctx.lease.lease_until_ms);
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let _recorder = metrics::set_default_local_recorder(&recorder);
        let before = fail_once(&fixture, command).await;
        let outcome = phases.renew_operation_lease(&fixture.ctx, renewed_at).await;
        assert_fault_consumed(&fixture, before).await;
        assert_eq!(
            outcome.unwrap(),
            Confirmed::Applied(expected.clone()),
            "{command}"
        );
        let rendered = recorder.handle().render();
        assert_renewal_measurement(&rendered, "aborted");
        assert_renewal_measurement(&rendered, "committed");
        assert!(!rendered.contains("outcome=\"unconfirmed\""), "{rendered}");
        expected_row.insert("op_lease", bson::serialize_to_document(&expected).unwrap());
        assert_single_row(&fixture, &expected_row).await;
        let mut renewed = fixture.ctx.clone();
        renewed.lease = expected;
        assert_eq!(
            fixture
                .store
                .read_admitted_sandbox_operation(
                    &fixture.ctx.sandbox_id,
                    layer2_core::sandbox_shard_id(fixture.ctx.resource_id()),
                )
                .await
                .unwrap(),
            Some(renewed)
        );
        assert_eq!(
            phases
                .renew_operation_lease(&fixture.ctx, renewed_at)
                .await
                .unwrap(),
            Confirmed::Superseded
        );
        assert_single_row(&fixture, &expected_row).await;
        fixture.drop_database().await;
    }

    let fixture = Fixture::open("CHRONO_TEST_MONGODB_FAILPOINT_URI", ActiveBudget).await;
    let expected_row = row(&fixture).await;
    let phases = fixture.store.sandbox_phases("reviving");
    let renewed_at = phases
        .server_time_ms()
        .await
        .unwrap()
        .max(fixture.now_ms + 1);
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let _recorder = metrics::set_default_local_recorder(&recorder);
    let before = fail_command_once(&fixture, "commitTransaction", 2, &[]).await;
    let outcome = phases.renew_operation_lease(&fixture.ctx, renewed_at).await;
    assert_fault_consumed(&fixture, before).await;
    assert!(matches!(outcome, Err(SandboxStoreError::Unavailable(_))));
    let rendered = recorder.handle().render();
    assert_renewal_measurement(&rendered, "unconfirmed");
    assert!(!rendered.contains("outcome=\"aborted\""), "{rendered}");
    assert!(!rendered.contains("outcome=\"committed\""), "{rendered}");
    assert_single_row(&fixture, &expected_row).await;
    fixture.drop_database().await;
}

fn assert_renewal_measurement(rendered: &str, outcome: &str) {
    let outcome = format!("outcome=\"{outcome}\"");
    assert!(
        rendered.lines().any(
            |line| line.starts_with("cma_lifecycle_transaction_seconds_count{")
                && line.contains("operation=\"revive_sandbox\"")
                && line.contains("phase=\"a\"")
                && line.contains(&outcome)
                && line.ends_with("} 1")
        ),
        "{rendered}"
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn sandbox_lease_refusal_reports_unconfirmed_when_abort_is_unacknowledged() {
    let fixture = Fixture::open("CHRONO_TEST_MONGODB_FAILPOINT_URI", ActiveBudget).await;
    let phases = fixture.store.sandbox_phases("reviving");
    let renewed_at = phases
        .server_time_ms()
        .await
        .unwrap()
        .max(fixture.now_ms + 1);
    let expected = fixture.ctx.lease.renew(renewed_at).unwrap();
    assert_eq!(
        phases
            .renew_operation_lease(&fixture.ctx, renewed_at)
            .await
            .unwrap(),
        Confirmed::Applied(expected)
    );
    let renewed_row = row(&fixture).await;
    for fail_abort in [false, true] {
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let _recorder = metrics::set_default_local_recorder(&recorder);
        let fault = if fail_abort {
            Some(fail_command_once(&fixture, "abortTransaction", 2, &[]).await)
        } else {
            None
        };
        let outcome = phases.renew_operation_lease(&fixture.ctx, renewed_at).await;
        if let Some(before) = fault {
            assert_fault_consumed(&fixture, before).await;
        }
        assert_eq!(outcome.unwrap(), Confirmed::Superseded);
        let rendered = recorder.handle().render();
        let (reported, excluded) = if fail_abort {
            ("unconfirmed", "refused")
        } else {
            ("refused", "unconfirmed")
        };
        assert_renewal_measurement(&rendered, reported);
        assert!(
            !rendered.contains(&format!("outcome=\"{excluded}\"")),
            "{rendered}"
        );
        assert_single_row(&fixture, &renewed_row).await;
    }
    fixture.drop_database().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn rollback_marker_retries_known_abort_once() {
    for command in ["update", "commitTransaction"] {
        let fixture = Fixture::open("CHRONO_TEST_MONGODB_FAILPOINT_URI", ActiveBudget).await;
        let mut expected_row = row(&fixture).await;
        let phases = fixture.store.sandbox_phases("reviving");
        let cause = RollbackCause::EffectRefused;
        let before = fail_once(&fixture, command).await;
        let outcome = phases
            .mark_fencing_rollback(&fixture.ctx, Some(cause))
            .await;
        assert_fault_consumed(&fixture, before).await;
        assert_eq!(outcome.unwrap(), Confirmed::Applied(cause), "{command}");
        let mut lease = fixture.ctx.lease.clone();
        lease.phase = OpExecPhase::FencingRollback;
        expected_row.insert("op_lease", bson::serialize_to_document(&lease).unwrap());
        expected_row.insert(
            "op_rollback_cause",
            bson::serialize_to_bson(&cause).unwrap(),
        );
        assert_single_row(&fixture, &expected_row).await;
        assert_eq!(fixture.read_lease().await, lease);
        assert_eq!(
            phases
                .mark_fencing_rollback(&fixture.ctx, Some(cause))
                .await
                .unwrap(),
            Confirmed::Replayed(cause)
        );
        assert_single_row(&fixture, &expected_row).await;
        fixture.drop_database().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn retry_scheduling_retries_known_abort_once() {
    for command in ["update", "commitTransaction"] {
        let fixture = Fixture::open("CHRONO_TEST_MONGODB_FAILPOINT_URI", ActiveBudget).await;
        let mut expected_row = row(&fixture).await;
        let phases = fixture.store.sandbox_phases("reviving");
        let ready_at = fixture.now_ms + 100;
        let before = fail_once(&fixture, command).await;
        let outcome = phases.schedule_retry(&fixture.ctx, ready_at).await;
        assert_fault_consumed(&fixture, before).await;
        assert_eq!(outcome.unwrap(), Confirmed::Applied(()), "{command}");
        expected_row.insert("op_attempt", i64::from(fixture.ctx.attempt + 1));
        expected_row.insert("op_retry_at_ms", ready_at);
        assert_single_row(&fixture, &expected_row).await;
        assert_eq!(fixture.read_lease().await, fixture.ctx.lease);
        assert_eq!(
            phases.schedule_retry(&fixture.ctx, ready_at).await.unwrap(),
            Confirmed::Superseded
        );
        assert_single_row(&fixture, &expected_row).await;
        fixture.drop_database().await;
    }
}
