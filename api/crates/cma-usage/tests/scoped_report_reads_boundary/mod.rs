use cma_usage::{report_read_rules::*, sandbox_metrics::GroupBy};

#[test]
fn scoped_rows_bind_the_actual_owner_and_agent() {
    assert_eq!(report_scope_owner("member", false), Some("member"));
    assert_eq!(report_scope_owner("operator", true), None);
    assert!(report_live_owner(false, "member", None));
    assert!(report_live_owner(false, "member", Some(Some("member"))));
    assert!(!report_live_owner(false, "member", Some(None)));
    assert!(!report_live_owner(false, "member", Some(Some("another"))));
    assert!(report_live_owner(true, "operator", Some(None)));
    assert!(report_agent_pin(Some("sandbox"), "sandbox"));
    assert!(!report_agent_pin(Some("original"), "moved"));
    assert!(!report_agent_pin(None, "sandbox"));
}

#[test]
fn scoped_series_preserves_labels_and_ranked_refusal() {
    for (family, label) in [
        (ReportChartFamily::Total, "chart_total"),
        (ReportChartFamily::ExplicitOwner, "chart_explicit_owner"),
        (ReportChartFamily::RankedOwner, "chart_owner"),
        (ReportChartFamily::RankedSandbox, "chart_sandbox"),
    ] {
        assert_eq!(report_chart_family_label(&family), label);
    }
    assert!(matches!(
        report_chart_route(GroupBy::Owner, Some("owner"), true),
        ReportChartRoute::Family(ReportChartFamily::ExplicitOwner)
    ));
    assert!(matches!(
        report_chart_route(GroupBy::Owner, None, true),
        ReportChartRoute::Family(ReportChartFamily::RankedOwner)
    ));
    assert!(matches!(
        report_chart_route(GroupBy::Sandbox, Some("sandbox"), true),
        ReportChartRoute::SpecificSandbox {
            verify_initial: true
        }
    ));
    assert!(matches!(
        report_chart_route(GroupBy::Sandbox, Some("sandbox"), false),
        ReportChartRoute::SpecificSandbox {
            verify_initial: false
        }
    ));
    assert!(matches!(
        report_chart_manifest_read(ReportChartFamily::RankedSandbox, Some(false)),
        ReportChartRead::Busy
    ));
    assert!(matches!(
        report_chart_manifest_read(ReportChartFamily::ExplicitOwner, Some(false)),
        ReportChartRead::Source
    ));
    assert!(matches!(
        report_chart_manifest_read(ReportChartFamily::RankedOwner, None),
        ReportChartRead::Source
    ));
    assert!(matches!(
        report_chart_manifest_read(ReportChartFamily::RankedOwner, Some(true)),
        ReportChartRead::Projection
    ));
}
