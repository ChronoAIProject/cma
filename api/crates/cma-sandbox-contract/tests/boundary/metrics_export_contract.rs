use cma_sandbox_contract::sandbox_metrics::{
    decode_export, decode_raw_export, decode_reporting_export, selector, MetricsExportError,
    RawSample, Sample, Selection, SourceMetric, MAX_RESPONSE_BYTES,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

const CPU: &str = "container_cpu_usage_seconds_total";
const MEMORY: &str = "container_memory_working_set_bytes";
const USED: &str = "kubelet_volume_stats_used_bytes";
const CAPACITY: &str = "kubelet_volume_stats_capacity_bytes";
const RESOURCE: &str = "/metrics/resource";
const VOLUME: &str = "/metrics";

fn selection(names: &[String], metric: SourceMetric) -> Selection<'_> {
    Selection {
        cluster: "fixture-cluster",
        namespace: "fixture-scope",
        metric,
        names,
        from: 1,
        to: 60,
    }
}

fn labels(metric: &str, path: &str, name_key: &str, name: &str) -> Value {
    let mut labels = json!({
        "__name__": metric, "cluster": "fixture-cluster", "namespace": "fixture-scope",
        "job": "kubelet", "metrics_path": path,
    });
    labels[name_key] = name.into();
    if name_key == "pod" {
        labels["container"] = "runtime".into();
    }
    labels
}

fn row(labels: &Value, timestamps: Value, values: Value) -> Value {
    json!({ "metric": labels, "timestamps": timestamps, "values": values })
}

fn assert_rejected(body: &[u8], selected: &Selection<'_>, error: MetricsExportError) {
    assert_eq!(decode_export(body, selected), Err(error));
    assert_eq!(decode_raw_export(body, selected), Err(error));
    assert!(matches!(decode_reporting_export(body, selected), Err(actual) if actual == error));
}

#[test]
fn selectors_preserve_all_metric_routes_and_literal_name_order() {
    use SourceMetric::*;

    let names = ["z..pvc".into(), "a_b-c".into(), "z..pvc".into()];
    let scope = r#"cluster="fixture-cluster",namespace="fixture-scope",job="kubelet""#;
    let pod = r#"pod=~"^(?:z\\.\\.pvc|a_b-c|z\\.\\.pvc)$",container="runtime""#;
    let pvc = r#"persistentvolumeclaim=~"^(?:z\\.\\.pvc|a_b-c|z\\.\\.pvc)$""#;
    for (metric, prefix, path, identity) in [
        (CpuCounter, CPU, RESOURCE, pod),
        (WorkingSet, MEMORY, RESOURCE, pod),
        (VolumeUsed, USED, VOLUME, pvc),
        (VolumeCapacity, CAPACITY, VOLUME, pvc),
    ] {
        assert_eq!(
            selector(&selection(&names, metric)),
            Ok(format!(
                r#"{prefix}{{{scope},metrics_path="{path}",{identity}}}"#
            ))
        );
    }
    let invalid = ["valid".into(), "a|b".into()];
    assert_eq!(
        selector(&selection(&invalid, VolumeUsed)),
        Err(MetricsExportError::InvalidSelection)
    );
}

#[test]
fn all_metric_routes_check_required_labels_and_keep_extra_labels() {
    use SourceMetric::*;

    let names = ["unobserved".into(), "instance.one".into()];
    let invalid = MetricsExportError::InvalidResponse;
    for (metric, provider_name, path, key, other_key) in [
        (CpuCounter, CPU, RESOURCE, "pod", "persistentvolumeclaim"),
        (WorkingSet, MEMORY, RESOURCE, "pod", "persistentvolumeclaim"),
        (VolumeUsed, USED, VOLUME, "persistentvolumeclaim", "pod"),
        (
            VolumeCapacity,
            CAPACITY,
            VOLUME,
            "persistentvolumeclaim",
            "pod",
        ),
    ] {
        let selected = selection(&names, metric);
        let mut valid = labels(provider_name, path, key, &names[1]);
        valid[other_key] = "unrelated".into();
        valid["extra"] = " A ".into();
        if key == "persistentvolumeclaim" {
            valid["container"] = "unrelated".into();
        }
        let make_row = |labels: &Value| row(labels, json!([1_001]), json!([4.5])).to_string();
        let body = make_row(&valid);
        let chart = decode_export(body.as_bytes(), &selected).unwrap();
        assert_eq!(chart.len(), 1);
        assert_eq!(chart[0].metric, metric);
        assert_eq!(chart[0].name, "instance.one");
        assert_eq!(serde_json::to_value(&chart[0].labels).unwrap(), valid);
        let raw = decode_raw_export(body.as_bytes(), &selected).unwrap();
        assert_eq!(raw.len(), 1);
        assert_eq!(raw[0].metric(), metric);
        assert_eq!(raw[0].name(), "instance.one");
        assert_eq!(raw[0].label("extra"), Some(" A "));
        assert_eq!(
            raw[0].samples(),
            &[RawSample {
                timestamp_ms: 1_001,
                value: 4.5
            }]
        );

        let mut required = vec![
            "__name__",
            "cluster",
            "namespace",
            "job",
            "metrics_path",
            key,
        ];
        if key == "pod" {
            required.push("container");
        } else {
            let mut without_container = valid.clone();
            without_container
                .as_object_mut()
                .unwrap()
                .remove("container");
            let body = make_row(&without_container);
            let raw = decode_raw_export(body.as_bytes(), &selected).unwrap();
            assert_eq!(raw[0].label("container"), None);
        }
        for field in required {
            let mut missing = valid.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert_rejected(make_row(&missing).as_bytes(), &selected, invalid);

            let mut mismatched = valid.clone();
            mismatched[field] = format!("{} ", valid[field].as_str().unwrap()).into();
            assert_rejected(make_row(&mismatched).as_bytes(), &selected, invalid);
        }
        let mut wrong_type = valid.clone();
        wrong_type["extra"] = 3.into();
        assert_rejected(make_row(&wrong_type).as_bytes(), &selected, invalid);
    }
}

#[test]
fn row_shape_and_line_separators_keep_serde_refusals() {
    let names = ["sample-one".into()];
    let selected = selection(&names, SourceMetric::CpuCounter);
    let labels = labels(CPU, RESOURCE, "pod", &names[0]);
    let good = row(&labels, json!([1_250]), json!([2.5]));
    let invalid = MetricsExportError::InvalidResponse;

    for field in ["metric", "timestamps", "values"] {
        let mut missing = good.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert_rejected(missing.to_string().as_bytes(), &selected, invalid);
        let mut wrong_type = good.clone();
        wrong_type[field] = Value::Null;
        assert_rejected(wrong_type.to_string().as_bytes(), &selected, invalid);
    }
    for field in ["status", "isPartial", "Metric"] {
        let mut extra = good.clone();
        extra[field] = true.into();
        assert_rejected(extra.to_string().as_bytes(), &selected, invalid);
    }
    for body in [
        format!(r#"{{"metric":{labels},"timestamps":[1250],"values":[2],"values":[3]}}"#),
        format!("{good}\n "),
        format!("{good} {good}"),
        format!(r#"{{"metric":{labels},"timestamps":[1250],"values":[1e400]}}"#),
        format!(r#"{{"metric":{labels},"timestamps":[1250.0],"values":[2.5]}}"#),
        format!(r#"{{"metric":{labels},"timestamps":[1250],"values":["2.5"]}}"#),
        format!(r#"{{"metric":{labels},"timestamps":[1250],"values":[]}}"#),
        format!(r#"{{"metric":{labels},"timestamps":[],"values":[2.5]}}"#),
    ] {
        assert_rejected(body.as_bytes(), &selected, invalid);
    }
    assert_rejected(b"\xff", &selected, invalid);

    let duplicate_label = format!(
        r#"{{"metric":{{"pod":"wrong",{},"extra":"first","extra":"last"}},"timestamps":[1250],"values":[2.5]}}"#,
        labels.to_string().trim_matches(['{', '}']),
    );
    let decoded = decode_raw_export(duplicate_label.as_bytes(), &selected).unwrap();
    assert_eq!(decoded[0].name(), "sample-one");
    assert_eq!(decoded[0].label("extra"), Some("last"));

    let positional = format!("\n\n[{labels},[2.5],[1250]]\r\n{good}\r\n\n");
    let decoded = decode_raw_export(positional.as_bytes(), &selected).unwrap();
    assert_eq!(decoded.len(), 1);
    assert_eq!(
        decoded[0].samples(),
        &[RawSample {
            timestamp_ms: 1_250,
            value: 2.5
        }]
    );
    assert!(decode_raw_export(b"\n\n", &selected).unwrap().is_empty());

    let empty_row = row(&labels, json!([]), json!([])).to_string();
    let decoded = decode_raw_export(empty_row.as_bytes(), &selected).unwrap();
    assert_eq!(decoded.len(), 1);
    assert!(decoded[0].samples().is_empty());
}

#[test]
fn body_row_and_millisecond_bounds_are_inclusive() {
    let names = ["sample-one".into()];
    let mut selected = selection(&names, SourceMetric::CpuCounter);
    let labels = labels(CPU, RESOURCE, "pod", &names[0]);
    let invalid = MetricsExportError::InvalidResponse;
    let good = row(&labels, json!([60_000, 1_000]), json!([2.5, 1.25]));
    let decoded = decode_raw_export(good.to_string().as_bytes(), &selected).unwrap();
    assert_eq!(
        decoded[0].samples(),
        &[
            RawSample {
                timestamp_ms: 1_000,
                value: 1.25
            },
            RawSample {
                timestamp_ms: 60_000,
                value: 2.5
            },
        ]
    );
    for t in [999, 60_001] {
        let bad = row(&labels, json!([1_001, t]), json!([1, 2]));
        assert_rejected(bad.to_string().as_bytes(), &selected, invalid);
    }

    let repeated = |count: usize| {
        format!(
            r#"{{"metric":{labels},"timestamps":[{}1000],"values":[{}1]}}"#,
            "1000,".repeat(count - 1),
            "1,".repeat(count - 1),
        )
    };
    let exact = repeated(300_000);
    let late = row(&labels, json!([60_000]), json!([2.5]));
    let across_rows = format!("{exact}\n{late}");
    let decoded = decode_raw_export(across_rows.as_bytes(), &selected).unwrap();
    assert_eq!(decoded[0].samples().len(), 2);
    assert_rejected(repeated(300_001).as_bytes(), &selected, invalid);

    let body = vec![b'\n'; MAX_RESPONSE_BYTES + 1];
    assert!(decode_raw_export(&body[..MAX_RESPONSE_BYTES], &selected)
        .unwrap()
        .is_empty());
    assert_rejected(&body, &selected, invalid);
    selected.to = u64::MAX / 1_000;
    selected.from = selected.to - 1;
    assert!(decode_raw_export(b"", &selected).unwrap().is_empty());
    selected.to += 1;
    assert_rejected(b"", &selected, invalid);
    selected.cluster = "";
    assert_rejected(&body, &selected, MetricsExportError::InvalidSelection);
}

#[test]
fn raw_and_reporting_keep_their_distinct_series_orders() {
    let names = ["zulu".into(), "alpha".into()];
    let selected = selection(&names, SourceMetric::CpuCounter);
    let make = |name: &str, incarnation: &str, timestamp: u64, value: u64| {
        let mut labels = labels(CPU, RESOURCE, "pod", name);
        labels["a_incarnation"] = Value::String(String::from(incarnation));
        row(&labels, json!([timestamp]), json!([value]))
    };
    let alpha = make("alpha", "third", 2_000, 4);
    let zulu = make("zulu", "first", 3_000, 7);
    let zulu_earlier = make("zulu", "first", 1_000, 9);
    let body = format!("{alpha}\n{zulu}\n{zulu_earlier}");
    let raw = decode_raw_export(body.as_bytes(), &selected).unwrap();
    assert_eq!(
        raw.iter().map(|series| series.name()).collect::<Vec<_>>(),
        ["zulu", "alpha"]
    );
    assert_eq!(
        raw[0].samples(),
        &[
            RawSample {
                timestamp_ms: 1_000,
                value: 9.0
            },
            RawSample {
                timestamp_ms: 3_000,
                value: 7.0
            },
        ]
    );
    let chart = decode_reporting_export(body.as_bytes(), &selected).unwrap();
    assert!(chart.ambiguous_names.is_empty());
    assert_eq!(
        chart
            .series
            .iter()
            .map(|series| series.name.as_str())
            .collect::<Vec<_>>(),
        ["alpha", "zulu"]
    );
    assert_eq!(decode_export(body.as_bytes(), &selected), Ok(chart.series));
}

#[test]
fn reports_preserve_first_zero_bits_and_raw_requires_bit_identity_and_presence() {
    let names = ["sample-one".into()];
    let selected = selection(&names, SourceMetric::CpuCounter);
    let labels = labels(CPU, RESOURCE, "pod", &names[0]);
    let body = |first, second| {
        format!(
            r#"{{"metric":{labels},"timestamps":[2000,1250],"values":[1,{first}]}}
{{"metric":{labels},"timestamps":[1250],"values":[{second}]}}"#
        )
    };
    let invalid = MetricsExportError::InvalidResponse;
    for (first, second, expected_bits) in
        [("-0.0", "0.0", 0x8000_0000_0000_0000), ("0.0", "-0.0", 0)]
    {
        let mixed = body(first, second);
        let chart = decode_export(mixed.as_bytes(), &selected).unwrap();
        assert_eq!(chart[0].samples.len(), 2);
        assert_eq!(chart[0].samples[0].at, 1.25);
        assert_eq!(chart[0].samples[0].value.unwrap().to_bits(), expected_bits);
        assert_eq!(
            chart[0].samples[1],
            Sample {
                at: 2.0,
                value: Some(1.0)
            }
        );
        assert_eq!(decode_raw_export(mixed.as_bytes(), &selected), Err(invalid));

        let identical = body(first, first);
        let raw = decode_raw_export(identical.as_bytes(), &selected).unwrap();
        assert_eq!(raw[0].samples().len(), 2);
        assert_eq!(raw[0].samples()[0].value.to_bits(), expected_bits);
    }
    let absent = body("null", "null");
    let chart = decode_export(absent.as_bytes(), &selected).unwrap();
    assert_eq!(
        chart[0].samples[0],
        Sample {
            at: 1.25,
            value: None
        }
    );
    assert_eq!(
        decode_raw_export(absent.as_bytes(), &selected),
        Err(invalid)
    );
    assert_rejected(body("1", "-0.25").as_bytes(), &selected, invalid);
}

#[test]
fn ambiguity_is_per_name_and_a_later_invalid_row_still_refuses_all_modes() {
    let names = ["zulu".into(), "alpha".into(), "middle".into()];
    let selected = selection(&names, SourceMetric::CpuCounter);
    let make = |name: &str, incarnation: &str, timestamp: u64, value: u64| {
        let mut labels = labels(CPU, RESOURCE, "pod", name);
        labels["container_id"] = Value::String(String::from(incarnation));
        row(&labels, json!([timestamp]), json!([value]))
    };
    let conflict_a = make("zulu", "one", 1_250, 2);
    let conflict_b = make("zulu", "one", 1_250, 3);
    let after_conflict = make("zulu", "two", 2_250, 4);
    let duplicate_name_a = make("alpha", "one", 1_250, 5);
    let duplicate_name_b = make("alpha", "two", 2_250, 6);
    let duplicate_name_c = make("alpha", "three", 3_250, 7);
    let healthy = make("middle", "one", 1_250, 8);
    let outside = make("outside", "one", 1_250, 9);
    let invalid = MetricsExportError::InvalidResponse;

    let one = format!("{duplicate_name_a}\n{healthy}\n{duplicate_name_b}");
    let chart = decode_reporting_export(one.as_bytes(), &selected).unwrap();
    assert_eq!(chart.ambiguous_names, BTreeSet::from(["alpha".into()]));
    assert_eq!(chart.series.len(), 1);
    assert_eq!(chart.series[0].name, "middle");
    assert_eq!(decode_export(one.as_bytes(), &selected), Err(invalid));

    let none = format!("{duplicate_name_a}\n{healthy}");
    let chart = decode_reporting_export(none.as_bytes(), &selected).unwrap();
    assert!(chart.ambiguous_names.is_empty());
    assert_eq!(decode_export(none.as_bytes(), &selected), Ok(chart.series));

    for body in [
        format!("{conflict_a}\n{duplicate_name_b}\n{healthy}\n{conflict_b}\n{after_conflict}\n{duplicate_name_a}\n{duplicate_name_c}"),
        format!("{after_conflict}\n{duplicate_name_a}\n{conflict_b}\n{duplicate_name_c}\n{healthy}\n{duplicate_name_b}\n{conflict_a}"),
    ] {
        let chart = decode_reporting_export(body.as_bytes(), &selected).unwrap();
        assert_eq!(chart.ambiguous_names, BTreeSet::from(["alpha".into(), "zulu".into()]));
        assert_eq!(chart.series.len(), 1);
        assert_eq!(chart.series[0].name, "middle");
        assert_eq!(chart.series[0].samples, vec![Sample { at: 1.25, value: Some(8.0) }]);
        assert_eq!(decode_export(body.as_bytes(), &selected), Err(invalid));
        assert_eq!(decode_raw_export(body.as_bytes(), &selected), Err(invalid));
        assert_rejected(format!("{body}\n{outside}").as_bytes(), &selected, invalid);
    }
}
