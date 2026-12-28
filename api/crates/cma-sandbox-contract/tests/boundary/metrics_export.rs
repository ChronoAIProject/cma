use cma_sandbox_contract::sandbox_metrics::{
    decode_export, decode_raw_export, decode_reporting_export, selector, MetricsExportError,
    RawSample, Sample, Selection, SourceMetric, MAX_RESPONSE_BYTES,
};
use std::collections::BTreeSet;

struct OwnedSelection {
    cluster: String,
    namespace: String,
    names: Vec<String>,
    metric: SourceMetric,
    from: u64,
    to: u64,
}

impl OwnedSelection {
    fn borrowed(&self) -> Selection<'_> {
        Selection {
            cluster: &self.cluster,
            namespace: &self.namespace,
            names: &self.names,
            metric: self.metric,
            from: self.from,
            to: self.to,
        }
    }
}

fn selection() -> OwnedSelection {
    OwnedSelection {
        cluster: "prod".into(),
        namespace: "runtime".into(),
        names: vec!["cold-claim".into()],
        metric: SourceMetric::CpuCounter,
        from: 1,
        to: 60,
    }
}
#[test]
fn selectors_are_exact_and_never_accept_query_language() {
    let mut s = selection();
    assert!(selector(&s.borrowed())
        .unwrap()
        .contains("container=\"runtime\""));
    assert!(selector(&s.borrowed())
        .unwrap()
        .contains("^(?:cold-claim)$"));
    for v in [".*", "x\"} or up", "a|b", "x\\y", "a,b"] {
        s.names = vec![v.into()];
        assert!(selector(&s.borrowed()).is_err());
    }
}
#[test]
fn raw_timestamps_are_preserved_and_cadvisor_is_refused() {
    let mut row = serde_json::json!({"metric":{"__name__":"container_cpu_usage_seconds_total","cluster":"prod","namespace":"runtime","pod":"cold-claim","container":"runtime","job":"kubelet","metrics_path":"/metrics/resource"},"timestamps":[1250,30500],"values":[2,4]});
    let bytes = serde_json::to_vec(&row).unwrap();
    assert_eq!(
        decode_export(&bytes, &selection().borrowed()).unwrap()[0].samples[0].at,
        1.25
    );
    row["metric"]["metrics_path"] = "/metrics/cadvisor".into();
    assert!(decode_export(&serde_json::to_vec(&row).unwrap(), &selection().borrowed()).is_err());
    assert!(decode_export(
        b"{\"status\":\"success\",\"isPartial\":true}",
        &selection().borrowed()
    )
    .is_err());
}

#[test]
fn chart_export_keeps_stale_timestamps_and_rejects_conflicting_samples() {
    let mut row = serde_json::json!({
        "metric": {
            "__name__": "container_cpu_usage_seconds_total", "cluster": "prod",
            "namespace": "runtime", "pod": "cold-claim", "container": "runtime",
            "job": "kubelet", "metrics_path": "/metrics/resource",
        },
        "timestamps": [1250, 15500, 30500],
        "values": [2, null, 4],
    });
    let input = format!("{row}\n{row}");
    let decoded = decode_export(input.as_bytes(), &selection().borrowed()).unwrap();
    assert_eq!(
        decoded[0].samples,
        vec![
            Sample {
                at: 1.25,
                value: Some(2.0)
            },
            Sample {
                at: 15.5,
                value: None
            },
            Sample {
                at: 30.5,
                value: Some(4.0)
            },
        ]
    );
    assert!(decode_raw_export(input.as_bytes(), &selection().borrowed()).is_err());

    let stale = row.to_string();
    row["values"][1] = 3.into();
    assert!(decode_export(
        format!("{stale}\n{row}").as_bytes(),
        &selection().borrowed()
    )
    .is_err());
    row["values"][1] = serde_json::Value::Null;
    row["timestamps"][1] = 999.into();
    assert!(decode_export(row.to_string().as_bytes(), &selection().borrowed()).is_err());
}

#[test]
fn reporting_export_withholds_only_names_with_multiple_label_sets() {
    let mut selected = selection();
    selected.names.push("healthy-claim".into());
    let row = |name, node, timestamp| {
        serde_json::json!({
            "metric": {
                "__name__": selected.metric.name(), "cluster": selected.cluster,
                "namespace": selected.namespace, "pod": name, "node": node,
                "job": "kubelet", "metrics_path": "/metrics/resource", "container": "runtime",
            },
            "timestamps": [timestamp], "values": [3],
        })
    };
    let old = row("cold-claim", "old-node", 1200);
    let current = row("cold-claim", "new-node", 2200);
    let third = row("cold-claim", "third-node", 3200);
    let healthy = row("healthy-claim", "fixture-node", 4200);
    let input = format!("{old}\n{current}\n{third}\n{healthy}");
    let result = decode_reporting_export(input.as_bytes(), &selected.borrowed()).unwrap();
    assert_eq!(
        result.ambiguous_names,
        BTreeSet::from(["cold-claim".into()])
    );
    assert_eq!(result.series.len(), 1);
    assert_eq!(result.series[0].name, "healthy-claim");
    assert!(decode_export(input.as_bytes(), &selected.borrowed()).is_err());
    assert_eq!(
        decode_raw_export(input.as_bytes(), &selected.borrowed())
            .unwrap()
            .len(),
        4
    );

    let out_of_scope = row("unselected-claim", "fixture-node", 5200);
    let invalid_input = format!("{input}\n{out_of_scope}");
    assert!(decode_reporting_export(invalid_input.as_bytes(), &selected.borrowed()).is_err());
}

#[test]
fn reporting_export_isolates_conflicting_timestamps_for_one_name() {
    let mut selected = selection();
    selected.names.push("healthy-claim".into());
    let make_row = |name: &str, value: Option<f64>| {
        serde_json::json!({
            "metric": {
                "__name__": selected.metric.name(), "cluster": selected.cluster,
                "namespace": selected.namespace, "pod": name, "container": "runtime",
                "job": "kubelet", "metrics_path": "/metrics/resource",
            },
            "timestamps": [1250], "values": [value],
        })
    };
    let healthy = make_row("healthy-claim", Some(5.));
    let original = make_row("cold-claim", Some(2.));
    for conflict in [Some(3.), None] {
        let conflicting = make_row("cold-claim", conflict);
        for input in [
            format!("{original}\n{healthy}\n{conflicting}"),
            format!("{conflicting}\n{healthy}\n{original}"),
        ] {
            let decoded = decode_reporting_export(input.as_bytes(), &selected.borrowed()).unwrap();
            assert_eq!(
                decoded.ambiguous_names,
                BTreeSet::from(["cold-claim".into()])
            );
            assert_eq!(decoded.series.len(), 1);
            assert_eq!(decoded.series[0].name, "healthy-claim");
            assert_eq!(decoded.series[0].samples[0].value, Some(5.));
            assert!(decode_export(input.as_bytes(), &selected.borrowed()).is_err());
            assert!(decode_raw_export(input.as_bytes(), &selected.borrowed()).is_err());
        }
    }

    let input = format!("{original}\n{healthy}\n{original}");
    let decoded = decode_reporting_export(input.as_bytes(), &selected.borrowed()).unwrap();
    assert!(decoded.ambiguous_names.is_empty());
    assert!(decoded
        .series
        .iter()
        .all(|series| series.samples.len() == 1));
    assert_eq!(decoded.series.len(), 2);
}

#[test]
fn raw_export_preserves_milliseconds_and_container_identity_for_reused_names() {
    let mut selected = selection();
    selected.from = 9_007_199_254_740;
    selected.to = selected.from + 2;
    let timestamp = 9_007_199_254_740_993_u64;
    let row = |container, timestamp| {
        serde_json::json!({
            "metric": {
                "__name__": selected.metric.name(), "cluster": selected.cluster,
                "namespace": selected.namespace, "pod": selected.names[0],
                "job": "kubelet", "metrics_path": "/metrics/resource", "container": "runtime",
                "pod_uid": "fixture-pod", "container_id": container,
            },
            "timestamps": [timestamp], "values": [3.25],
        })
    };
    let raw = [
        row("one", timestamp),
        row("two", timestamp + 1),
        row("one", timestamp),
    ]
    .into_iter()
    .map(|row| row.to_string())
    .collect::<Vec<_>>()
    .join("\n");
    let parsed = decode_raw_export(raw.as_bytes(), &selected.borrowed()).unwrap();
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].label("container_id").unwrap(), "one");
    assert_eq!(parsed[0].label("absent"), None);
    assert_eq!(parsed[0].name(), "cold-claim");
    assert_eq!(parsed[0].metric(), SourceMetric::CpuCounter);
    assert_eq!(
        parsed[0].samples(),
        vec![RawSample {
            timestamp_ms: timestamp,
            value: 3.25
        }]
    );
    assert_eq!(parsed[1].samples()[0].timestamp_ms, timestamp + 1);
    assert!(decode_export(raw.as_bytes(), &selected.borrowed()).is_err());
}

#[test]
fn raw_export_refuses_conflicting_value_bits_in_either_order() {
    let make_row = |value| {
        serde_json::json!({
            "metric": {
                "__name__": "container_cpu_usage_seconds_total", "cluster": "prod",
                "namespace": "runtime", "pod": "cold-claim", "container": "runtime",
                "job": "kubelet", "metrics_path": "/metrics/resource",
            },
            "timestamps": [1250], "values": [value],
        })
    };
    let first = make_row(0.0).to_string();
    let second = make_row(-0.0).to_string();
    for input in [format!("{first}\n{second}"), format!("{second}\n{first}")] {
        assert!(decode_raw_export(input.as_bytes(), &selection().borrowed()).is_err());
        assert!(decode_export(input.as_bytes(), &selection().borrowed()).is_ok());
    }
}

#[test]
fn raw_export_rejects_mislabeled_or_incomplete_source() {
    let row = serde_json::json!({
        "metric": {
            "__name__": "container_cpu_usage_seconds_total", "cluster": "prod",
            "namespace": "runtime", "pod": "cold-claim", "container": "runtime",
            "job": "kubelet", "metrics_path": "/metrics/resource",
        },
        "timestamps": [1250], "values": [3.25],
    });
    for missing in ["__name__", "pod", "job", "metrics_path", "container"] {
        let mut incomplete = row.clone();
        incomplete["metric"]
            .as_object_mut()
            .unwrap()
            .remove(missing);
        assert!(
            decode_raw_export(incomplete.to_string().as_bytes(), &selection().borrowed()).is_err()
        );
    }
    let mut selected = selection();
    selected.metric = SourceMetric::WorkingSet;
    assert!(decode_raw_export(row.to_string().as_bytes(), &selected.borrowed()).is_err());
}

#[test]
fn selection_bounds_and_response_limit_keep_the_original_refusal_order() {
    let valid = selection();
    let reject = MetricsExportError::InvalidSelection;
    let response = MetricsExportError::InvalidResponse;
    let mut selected = valid.borrowed();

    assert_eq!(selected.validate(), Ok(()));
    assert_eq!(
        selector(&selected).unwrap(),
        "container_cpu_usage_seconds_total{cluster=\"prod\",namespace=\"runtime\",job=\"kubelet\",metrics_path=\"/metrics/resource\",pod=~\"^(?:cold-claim)$\",container=\"runtime\"}"
    );
    selected.to = selected.from + 86_400;
    assert_eq!(selected.validate(), Ok(()));
    selected.to += 1;
    assert_eq!(selected.validate(), Err(reject));
    selected.to = selected.from;
    assert_eq!(selected.validate(), Err(reject));

    let names = vec!["cold.claim".to_owned(); 101];
    selected = valid.borrowed();
    selected.names = &names[..100];
    assert_eq!(selected.validate(), Ok(()));
    selected.names = &names;
    assert_eq!(selected.validate(), Err(reject));
    selected.names = &[];
    assert_eq!(selected.validate(), Err(reject));

    let prefixed = vec!["cold.claim".to_owned(), "hot-claim".to_owned()];
    selected = valid.borrowed();
    selected.names = &prefixed;
    selected.metric = SourceMetric::VolumeCapacity;
    assert_eq!(
        selector(&selected).unwrap(),
        "kubelet_volume_stats_capacity_bytes{cluster=\"prod\",namespace=\"runtime\",job=\"kubelet\",metrics_path=\"/metrics\",persistentvolumeclaim=~\"^(?:cold\\\\.claim|hot-claim)$\"}"
    );

    selected = valid.borrowed();
    assert_eq!(MAX_RESPONSE_BYTES, 32 * 1024 * 1024);
    let too_large = vec![b'\n'; MAX_RESPONSE_BYTES + 1];
    assert!(decode_export(&too_large[..MAX_RESPONSE_BYTES], &selected)
        .unwrap()
        .is_empty());
    assert_eq!(decode_export(&too_large, &selected), Err(response));
    selected.cluster = "";
    assert_eq!(decode_export(&too_large, &selected), Err(reject));
    selected = valid.borrowed();
    selected.from = u64::MAX / 1_000;
    selected.to = selected.from + 1;
    assert_eq!(selected.validate(), Ok(()));
    assert_eq!(decode_raw_export(b"", &selected), Err(response));
}
