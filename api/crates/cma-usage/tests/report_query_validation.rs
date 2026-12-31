use cma_usage::sandbox_metrics::{
    GroupBy, Metric, MetricsError, OptionKind, OptionQuery, OwnerQuery, PageQuery, Range,
    ReportInput, ReportQuery, SeriesQuery, Sort, Status,
};
use serde_json::json;

const SANDBOX: &str = "sbx_0123456789abcdef0123456789abcdef";

fn invalid(error: MetricsError, expected: &str) {
    match error {
        MetricsError::Invalid(message) => assert_eq!(message, expected),
        other => panic!("expected an invalid input refusal, received {other:?}"),
    }
}

#[test]
fn report_filter_normalization_and_precedence() {
    let query = serde_json::from_value::<ReportInput>(json!({
        "filters": {
            "owner": " Owner ",
            "runtime_version": " Image ",
            "sandbox_id": SANDBOX,
            "agent_id": "agt_0123456789abcdef0123456789abcdef",
            "search": "\u{2003}İS\u{2003}",
            "statuses": ["failed", "retired", "rotating", "active", "active", "reviving",
                "provisioning", "retiring", "paused", "pausing", "failed"]
        }
    }))
    .unwrap()
    .validate(100_001)
    .unwrap();
    assert_eq!(
        (query.from, query.to, query.step_seconds),
        (13_560, 99_960, 60)
    );
    assert_eq!(query.filters.search, "i\u{307}s");
    assert_eq!(query.filters.owner.as_deref(), Some(" Owner "));
    assert_eq!(query.filters.runtime_version.as_deref(), Some(" Image "));
    assert_eq!(query.filters.sandbox_id.as_deref(), Some(SANDBOX));
    assert_eq!(
        query.filters.agent_id.as_deref(),
        Some("agt_0123456789abcdef0123456789abcdef")
    );
    assert_eq!(
        query.filters.statuses,
        [
            Status::Provisioning,
            Status::Active,
            Status::Pausing,
            Status::Paused,
            Status::Reviving,
            Status::Rotating,
            Status::Retiring,
            Status::Retired,
            Status::Failed
        ]
    );
    assert_eq!(
        serde_json::to_value(&query).unwrap()["filters"]["statuses"],
        json!([
            "provisioning",
            "active",
            "pausing",
            "paused",
            "reviving",
            "rotating",
            "retiring",
            "retired",
            "failed"
        ])
    );
    let error = serde_json::from_value::<ReportInput>(json!({
        "filters": {"statuses": ["installing"]}
    }))
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "unknown variant `installing`, expected one of `provisioning`, `active`, `pausing`, `paused`, `reviving`, `rotating`, `retiring`, `failed`, `retired`"
    );
    assert_eq!(
        query.effective_range(99_960),
        Range {
            from: 13_560,
            to: 99_840
        }
    );
    let tiny = ReportQuery {
        from: 2,
        to: 4,
        ..query
    };
    assert_eq!(tiny.effective_range(5), Range { from: 2, to: 2 });
    assert_eq!(tiny.effective_range(124), Range { from: 2, to: 4 });

    let blank_search = serde_json::from_value::<ReportInput>(json!({
        "filters": {"search": "\u{2003}"}
    }))
    .unwrap()
    .validate(100_001)
    .unwrap();
    assert_eq!(blank_search.filters.search, "");

    let mut input = serde_json::from_value::<ReportInput>(json!({
        "from": 1, "to": 604801, "step_seconds": 300,
        "filters": {"sandbox_id": "sbx_bad", "owner": " ", "search": "a\u{0085}z"}
    }))
    .unwrap();
    invalid(
        input.clone().validate(604_800).unwrap_err(),
        "Use a past half-open UTC range of at most 30 days.",
    );
    invalid(
        input.clone().validate(604_801).unwrap_err(),
        "step_seconds must be an allowed day-dividing multiple; minimum 600 seconds.",
    );
    input.step_seconds = None;
    invalid(
        input.clone().validate(604_801).unwrap_err(),
        "Invalid resource ID.",
    );
    input.filters.sandbox_id = Some(SANDBOX.into());
    invalid(
        input.clone().validate(604_801).unwrap_err(),
        "Invalid owner or runtime version.",
    );
    input.filters.owner = None;
    input.filters.runtime_version = Some("\u{2003}".into());
    invalid(
        input.clone().validate(604_801).unwrap_err(),
        "Invalid owner or runtime version.",
    );
    input.filters.runtime_version = None;
    invalid(
        input.validate(604_801).unwrap_err(),
        "Search must be a literal name or ID prefix of at most 128 characters.",
    );
}

#[test]
fn page_series_owner_and_option_refusals_keep_public_priority() {
    let page = PageQuery {
        limit: Some(201),
        sort: Sort::Owner,
        ..Default::default()
    };
    invalid(
        page.validate(false).unwrap_err(),
        "Use a valid cursor and limit from 1 through 200.",
    );
    let page = PageQuery {
        limit: None,
        cursor: Some("é".repeat(2048)),
        ..page
    };
    assert!(matches!(page.validate(false), Err(MetricsError::Forbidden)));
    assert_eq!(page.validate(true).unwrap(), 50);
    let page = PageQuery {
        limit: Some(200),
        cursor: Some(String::new()),
        ..page
    };
    assert_eq!(page.validate(true).unwrap(), 200);

    let mut series = SeriesQuery {
        metric: Metric::Cpu,
        group_by: GroupBy::Owner,
        series_id: Some(" ".into()),
        top: Some(21),
    };
    assert!(matches!(
        series.validate(false),
        Err(MetricsError::Forbidden)
    ));
    invalid(
        series.validate(true).unwrap_err(),
        "Invalid series selection; top must be from 1 through 20.",
    );
    series.top = Some(20);
    series.series_id = Some("\u{2003}".into());
    invalid(
        series.validate(true).unwrap_err(),
        "Invalid series selection; top must be from 1 through 20.",
    );
    series.series_id = Some("Owner".into());
    assert_eq!(series.validate(true).unwrap(), 20);
    series.group_by = GroupBy::Sandbox;
    series.top = None;
    series.series_id = Some(SANDBOX.into());
    assert_eq!(series.validate(false).unwrap(), 10);
    series.group_by = GroupBy::Total;
    invalid(
        series.validate(true).unwrap_err(),
        "Invalid series selection; top must be from 1 through 20.",
    );

    let owner = OwnerQuery {
        search: "\u{2003}".into(),
        limit: Some(0),
        cursor: None,
    };
    invalid(
        owner.validate().unwrap_err(),
        "Owner search must be a literal prefix of at most 128 characters.",
    );
    let owner = OwnerQuery {
        search: String::new(),
        limit: Some(0),
        cursor: None,
    };
    invalid(
        owner.validate().unwrap_err(),
        "Use a valid cursor and limit from 1 through 200.",
    );
    assert_eq!(OwnerQuery::default().validate().unwrap(), 50);
    let owner = OwnerQuery {
        search: "é".repeat(64),
        ..OwnerQuery::default()
    };
    assert_eq!(owner.validate().unwrap(), 50);
    let owner = OwnerQuery {
        search: "é".repeat(65),
        ..owner
    };
    invalid(
        owner.validate().unwrap_err(),
        "Owner search must be a literal prefix of at most 128 characters.",
    );

    let mut option = OptionQuery {
        kind: OptionKind::Sandbox,
        search: String::new(),
        owner: Some(" ".into()),
        selected: Some(SANDBOX.into()),
        cursor: None,
        limit: None,
    };
    assert_eq!(option.validate().unwrap(), 50);
    option.search = " ".into();
    invalid(
        option.validate().unwrap_err(),
        "Invalid filter option query.",
    );
    option.selected = None;
    assert_eq!(option.validate().unwrap(), 50);
    option.cursor = Some(String::new());
    invalid(
        option.validate().unwrap_err(),
        "Invalid filter option query.",
    );
    option.cursor = None;
    option.kind = OptionKind::Owner;
    invalid(
        option.validate().unwrap_err(),
        "Invalid filter option query.",
    );
}

#[test]
fn query_literal_fields_keep_unicode_blank_and_byte_boundaries() {
    let mut owner = OwnerQuery {
        search: "\u{a0}\u{2003}\u{3000}".into(),
        limit: Some(0),
        cursor: None,
    };
    invalid(
        owner.validate().unwrap_err(),
        "Owner search must be a literal prefix of at most 128 characters.",
    );

    owner.search = "\u{200b}".into();
    owner.limit = None;
    assert_eq!(owner.validate().unwrap(), 50);
    owner.search = "é".repeat(64);
    assert_eq!(owner.validate().unwrap(), 50);
    owner.search.push('é');
    invalid(
        owner.validate().unwrap_err(),
        "Owner search must be a literal prefix of at most 128 characters.",
    );

    let mut series = SeriesQuery {
        metric: Metric::Cpu,
        group_by: GroupBy::Owner,
        series_id: Some("\u{202f}".into()),
        top: None,
    };
    assert!(matches!(
        series.validate(false),
        Err(MetricsError::Forbidden)
    ));
    invalid(
        series.validate(true).unwrap_err(),
        "Invalid series selection; top must be from 1 through 20.",
    );
    series.series_id = Some("\u{200b}".into());
    assert_eq!(series.validate(true).unwrap(), 10);

    let input = serde_json::from_value::<ReportInput>(json!({
        "filters": {"owner": "\u{3000}", "search": "ordinary"}
    }))
    .unwrap();
    invalid(
        input.validate(100_001).unwrap_err(),
        "Invalid owner or runtime version.",
    );
}

#[test]
fn query_validation_preserves_fields_and_public_error_payloads() {
    let valid = ReportInput {
        from: Some(10),
        to: Some(135),
        step_seconds: Some(120),
        filters: cma_usage::sandbox_metrics::Filters {
            owner: Some(" Owner ".into()),
            sandbox_id: Some(SANDBOX.into()),
            agent_id: Some("agt_0123456789abcdef0123456789abcdef".into()),
            runtime_version: Some(" Version ".into()),
            search: "\u{2003}İX\u{2003}".into(),
            statuses: vec![Status::Failed, Status::Active, Status::Failed],
        },
    };
    let query = valid.clone().validate(135).unwrap();
    assert_eq!((query.from, query.to, query.step_seconds), (10, 135, 120));
    assert_eq!(query.filters.owner, valid.filters.owner);
    assert_eq!(query.filters.sandbox_id, valid.filters.sandbox_id);
    assert_eq!(query.filters.agent_id, valid.filters.agent_id);
    assert_eq!(query.filters.runtime_version, valid.filters.runtime_version);
    assert_eq!(query.filters.search, "i\u{307}x");
    assert_eq!(query.filters.statuses, [Status::Active, Status::Failed]);

    let step = ReportInput {
        step_seconds: Some(1),
        ..valid
    };
    invalid(
        step.validate(135).unwrap_err(),
        "step_seconds must be an allowed day-dividing multiple; minimum 60 seconds.",
    );

    let mut series = SeriesQuery {
        metric: Metric::Disk,
        group_by: GroupBy::Owner,
        series_id: Some("owner".into()),
        top: Some(16),
    };
    assert!(matches!(
        series.validate(false),
        Err(MetricsError::Forbidden)
    ));
    assert_eq!(series.validate(true).unwrap(), 16);
    series.series_id = Some("\u{2003}".into());
    invalid(
        series.validate(true).unwrap_err(),
        "Invalid series selection; top must be from 1 through 20.",
    );

    let mut owner = OwnerQuery {
        search: "é".repeat(64),
        limit: Some(127),
        cursor: Some("é".repeat(2048)),
    };
    assert_eq!(owner.validate().unwrap(), 127);
    owner.cursor.as_mut().unwrap().push('a');
    invalid(
        owner.validate().unwrap_err(),
        "Use a valid cursor and limit from 1 through 200.",
    );
    owner.search.push('a');
    invalid(
        owner.validate().unwrap_err(),
        "Owner search must be a literal prefix of at most 128 characters.",
    );
}
