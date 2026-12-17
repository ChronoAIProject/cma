use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn personal_report_matches_legacy_totals_and_sandbox_top_other_on_one_generation() {
    use crate::config::report_views::{ViewPolicy, WarmScope};
    use crate::store::migrations::usage_projections;

    let fixture = Fixture::new().await;
    let principal = "fixture-personal-owner";
    let scope = scope(principal, false);
    let legacy = &fixture.store;
    let aggregate = legacy.with_view_policy(ViewPolicy {
        aggregate_projections_enabled: true,
        view_scopes: vec![WarmScope {
            principal: principal.into(),
            admin: false,
            sandbox_id: None,
        }],
        ..Default::default()
    });
    for (collection, index) in usage_projections::inspect(&aggregate.db).await.unwrap() {
        aggregate
            .db
            .run_command(doc! {"createIndexes":collection,"indexes":[index]})
            .await
            .unwrap();
    }
    aggregate.require_projection_schema().await.unwrap();

    let at = now();
    let from = (at - 3600) / 60 * 60;
    let own: Vec<_> = (1..=3)
        .map(|id| {
            let mut row = state(id, from);
            row.owner = SubjectId(principal.into());
            row
        })
        .collect();
    let other_owner = state(4, from);
    let states = [own.as_slice(), std::slice::from_ref(&other_owner)].concat();
    seed(&aggregate, &states).await;
    for row in &states {
        super::super::allocated::measured_fixture(&aggregate, row, from).await;
    }

    let input = ReportInput {
        from: Some(from),
        to: Some(from + 180),
        step_seconds: Some(60),
        ..Default::default()
    };
    let pending = aggregate
        .submit(scope.clone(), input.validate(at).unwrap(), at)
        .await
        .unwrap();
    let lease = aggregate
        .claim_report("report:0", "personal-projection-fixture")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(lease.report.report_id, pending.report_id);
    let generated = crate::sandbox_metrics::generate_fixture(aggregate.clone(), &lease)
        .await
        .unwrap();
    assert_eq!(generated.summary.as_ref().unwrap().sandbox_count, 3);
    aggregate
        .finish_report(&lease, generated, true)
        .await
        .unwrap();
    let report = aggregate
        .report(&scope, &pending.report_id, now())
        .await
        .unwrap();
    assert_eq!(report.status, ReportStatus::Ready);
    assert!(report.report_complete);
    let manifest = aggregate
        .projected_manifest(&report)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(manifest.generation, lease.generation);
    assert!(manifest.has_family("chart_total"));
    assert!(manifest.has_family("chart_sandbox"));
    assert!(legacy.projected_manifest(&report).await.unwrap().is_none());

    let prefix = format!("/api/v1/usage/metrics/reports/{}/series", report.report_id);
    let mut cases = vec![
        ("total", "group_by=total".to_string()),
        ("top_other", "group_by=sandbox&top=1".to_string()),
    ];
    cases.push((
        "explicit",
        format!("group_by=sandbox&series_id={}", own[2].sandbox_id),
    ));
    for metric in ["cpu", "memory", "disk"] {
        for (kind, query) in &cases {
            let path = format!("{prefix}?metric={metric}&{query}");
            let (old, old_reads) =
                personal_series_receipt(&fixture, legacy, principal, &path).await;
            let (new, new_reads) =
                personal_series_receipt(&fixture, &aggregate, principal, &path).await;
            assert_eq!(old, new, "{metric} {kind}");
            assert_eq!(new["report_id"], report.report_id);
            assert_eq!(old_reads.0, 0);
            assert!(old_reads.1 > 0);
            let lines = new["lines"].as_array().unwrap();
            match *kind {
                "total" => {
                    assert!(new_reads.0 > 0);
                    assert_eq!(new_reads.1, 0);
                    assert_eq!(lines.len(), 1);
                    assert_eq!(lines[0]["id"], "total");
                    assert!(lines[0]["points"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|p| p["mean"] == 3.0));
                }
                "top_other" => {
                    assert!(new_reads.0 > 0);
                    assert!(new_reads.1 > 0);
                    assert_eq!(lines.len(), 2);
                    let other = lines.iter().find(|line| line["id"] == "other").unwrap();
                    assert!(other["points"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|p| p["mean"] == 2.0));
                    let top = lines.iter().find(|line| line["id"] != "other").unwrap();
                    assert!(own.iter().any(|row| top["id"] == row.sandbox_id.as_str()));
                }
                _ => {
                    assert_eq!(new_reads.0, 0);
                    assert!(new_reads.1 > 0);
                    assert_eq!(lines.len(), 1);
                }
            }
            println!(
                "personal projection parity generation={} {metric} {kind} lines={} observed={:?} legacy_reads={old_reads:?} aggregate_reads={new_reads:?}",
                lease.generation,
                lines.len(),
                lines.iter().map(|line| line["points"].as_array().unwrap().iter().find_map(|p| p["mean"].as_f64())).collect::<Vec<_>>()
            );
        }
    }
    let descriptor = aggregate
        .report(&scope, &pending.report_id, now())
        .await
        .unwrap();
    assert_eq!(
        aggregate
            .projected_manifest(&descriptor)
            .await
            .unwrap()
            .unwrap()
            .generation,
        manifest.generation
    );
    assert_eq!(
        super::super::allocated::request(
            &aggregate,
            "GET",
            &format!("{prefix}?metric=cpu&group_by=owner&top=1"),
            principal,
            false,
            serde_json::Value::Null,
        )
        .await
        .0,
        403,
    );
    aggregate.db.drop().await.unwrap();
}

async fn personal_series_receipt(
    fixture: &Fixture,
    store: &Arc<ReportingStore>,
    principal: &str,
    path: &str,
) -> (serde_json::Value, (usize, usize)) {
    use crate::store::migrations::usage_projections::COLLECTION;

    fixture.commands.clear();
    let (status, body) = super::super::allocated::request(
        store,
        "GET",
        path,
        principal,
        false,
        serde_json::Value::Null,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let commands = fixture.commands.started.lock().unwrap();
    let reads = |collection| {
        commands
            .iter()
            .filter(|(operation, command)| match operation.as_str() {
                "find" => command.get_str(operation).ok() == Some(collection),
                "aggregate" => {
                    collection == CHARTS
                        && command.get_str("aggregate").ok() == Some(CHARTS)
                        && command.get_array("pipeline").is_ok_and(|stages| {
                            stages.iter().any(|stage| {
                                stage
                                    .as_document()
                                    .is_some_and(|stage| stage.contains_key("$sort"))
                            })
                        })
                }
                "getMore" => command.get_str("collection").ok() == Some(collection),
                _ => false,
            })
            .count()
    };
    (body, (reads(COLLECTION), reads(CHARTS)))
}
