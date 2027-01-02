#![cfg(feature = "reporting")]

use cma_usage::{
    sandbox_metrics::{
        Filters, MetricsError, OwnerQuery, Report, ReportQuery, ReportStatus, Scope,
    },
    transaction_scope::Policy,
    ReportingStore,
};
use mongodb::{options::ClientOptions, Client};

#[tokio::test]
async fn checks_scope_before_owner_query() {
    let client = Client::with_options(ClientOptions::default()).unwrap();
    let store = ReportingStore::new(
        client.clone(),
        client.database("reporting_boundary"),
        b"fixture",
        Policy {
            open: |_| panic!("the transaction must not open"),
            commit: |_| panic!("the transaction must not commit"),
            abort: |_| panic!("the transaction must not abort"),
            backoff: |_| panic!("the transaction must not start"),
        },
    );
    let query = ReportQuery {
        from: 1500,
        to: 1560,
        step_seconds: 60,
        filters: Filters::default(),
    };
    let mut report = Report {
        schema_version: 1,
        report_id: "umr_fixture".into(),
        status: ReportStatus::Ready,
        report_complete: true,
        scope: Scope {
            principal: "fixture-owner".into(),
            admin: false,
        },
        effective_range: query.range(),
        query,
        as_of: 1800,
        measurement_cutoff: 1680,
        expires_at: 2400,
        allocation_watermark: String::new(),
        mapping_revision: 0,
        available_from: None,
        tracking_started_at: None,
        warnings: Vec::new(),
        source_health: "ready".into(),
        summary: None,
        poll_url: "/api/v1/usage/metrics/reports/umr_fixture".into(),
        retry_after_seconds: 2,
    };
    let invalid = OwnerQuery {
        limit: Some(0),
        ..OwnerQuery::default()
    };
    for (admin, invalid) in [(false, invalid.clone()), (true, invalid)] {
        report.scope.admin = admin;
        let denied = store
            .read_report_owners(
                &report,
                invalid,
                || -> Result<(), MetricsError> { panic!("refusal must precede the timer") },
                |page| std::future::ready(Ok(page)),
            )
            .await
            .unwrap_err();
        if admin {
            assert!(matches!(denied, MetricsError::Invalid(_)));
        } else {
            assert!(matches!(denied, MetricsError::Forbidden));
        }
    }

    let blocked = store
        .read_report_owners(
            &report,
            OwnerQuery::default(),
            || Err::<(), _>(MetricsError::Unavailable),
            |page| std::future::ready(Ok(page)),
        )
        .await;
    assert!(matches!(blocked, Err(MetricsError::Unavailable)));
}
