use cma_sandbox_adapter::{
    sandbox_metrics::{
        decode_export, decode_raw_export, selector, RawSample, Sample, Selection, SourceMetric,
    },
    AdapterError,
};
use serde_json::{json, Value};

const MAX_RESPONSE_BYTES: usize = 33_554_432;
const CPU: &str = "container_cpu_usage_seconds_total";
const MEMORY: &str = "container_memory_working_set_bytes";
const USED: &str = "kubelet_volume_stats_used_bytes";
const CAPACITY: &str = "kubelet_volume_stats_capacity_bytes";
const RESOURCE: &str = "/metrics/resource";
const VOLUME: &str = "/metrics";

fn selection(names: &[String], metric: SourceMetric) -> Selection {
    Selection {
        cluster: "fixture-cluster".into(),
        namespace: "fixture-scope".into(),
        metric,
        names: names.to_vec(),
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

fn invalid_response() -> AdapterError {
    AdapterError::Unavailable("monitoring response is incomplete, ambiguous or invalid".into())
}

fn assert_rejected(body: &[u8], selected: &Selection, error: AdapterError) {
    assert_eq!(decode_export(body, selected), Err(error.clone()));
    assert_eq!(decode_raw_export(body, selected), Err(error));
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
        Err(AdapterError::Rejected(
            "invalid bounded monitoring selection".into()
        ))
    );
}

#[test]
fn all_metric_routes_check_required_labels_and_keep_extra_labels() {
    use SourceMetric::*;

    let names = ["unobserved".into(), "instance.one".into()];
    let invalid = invalid_response();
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
            assert_rejected(make_row(&missing).as_bytes(), &selected, invalid.clone());

            let mut mismatched = valid.clone();
            mismatched[field] = format!("{} ", valid[field].as_str().unwrap()).into();
            assert_rejected(make_row(&mismatched).as_bytes(), &selected, invalid.clone());
        }
        let mut wrong_type = valid.clone();
        wrong_type["extra"] = 3.into();
        assert_rejected(make_row(&wrong_type).as_bytes(), &selected, invalid.clone());
    }
}

#[test]
fn row_shape_and_line_separators_keep_serde_refusals() {
    let names = ["sample-one".into()];
    let selected = selection(&names, SourceMetric::CpuCounter);
    let labels = labels(CPU, RESOURCE, "pod", &names[0]);
    let good = row(&labels, json!([1_250]), json!([2.5]));
    let invalid = invalid_response();

    for field in ["metric", "timestamps", "values"] {
        let mut missing = good.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert_rejected(missing.to_string().as_bytes(), &selected, invalid.clone());
        let mut wrong_type = good.clone();
        wrong_type[field] = Value::Null;
        assert_rejected(
            wrong_type.to_string().as_bytes(),
            &selected,
            invalid.clone(),
        );
    }
    for field in ["status", "isPartial", "Metric"] {
        let mut extra = good.clone();
        extra[field] = true.into();
        assert_rejected(extra.to_string().as_bytes(), &selected, invalid.clone());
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
        assert_rejected(body.as_bytes(), &selected, invalid.clone());
    }
    assert_rejected(b"\xff", &selected, invalid.clone());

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
    let invalid = invalid_response();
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
        assert_rejected(bad.to_string().as_bytes(), &selected, invalid.clone());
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
    assert_rejected(repeated(300_001).as_bytes(), &selected, invalid.clone());

    let body = vec![b'\n'; MAX_RESPONSE_BYTES + 1];
    assert!(decode_raw_export(&body[..MAX_RESPONSE_BYTES], &selected)
        .unwrap()
        .is_empty());
    assert_rejected(&body, &selected, invalid.clone());
    selected.to = u64::MAX / 1_000;
    selected.from = selected.to - 1;
    assert!(decode_raw_export(b"", &selected).unwrap().is_empty());
    selected.to += 1;
    assert_rejected(b"", &selected, invalid.clone());
    selected.cluster.clear();
    assert_rejected(
        &body,
        &selected,
        AdapterError::Rejected("invalid bounded monitoring selection".into()),
    );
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
    let invalid = invalid_response();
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
        assert_eq!(
            decode_raw_export(mixed.as_bytes(), &selected),
            Err(invalid.clone())
        );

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
        Err(invalid.clone())
    );
    assert_rejected(body("1", "-0.25").as_bytes(), &selected, invalid.clone());
}
