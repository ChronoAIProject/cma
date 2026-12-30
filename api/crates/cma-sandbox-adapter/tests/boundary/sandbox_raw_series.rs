use cma_sandbox_adapter::sandbox_metrics::{
    decode_raw_export, RawPhysicalSeries, Selection, SourceMetric,
};
use serde_json::{json, Value};

fn raw_series(timestamps: Value, values: Value) -> RawPhysicalSeries {
    let names = ["fixture.pod-19".to_owned()];
    let selection = Selection {
        cluster: "cluster-fixture".into(),
        namespace: "namespace-fixture".into(),
        names: names.to_vec(),
        metric: SourceMetric::WorkingSet,
        from: 1,
        to: 3,
    };
    let fixture = json!({
        "metric": {
            "__name__": "container_memory_working_set_bytes",
            "cluster": "cluster-fixture",
            "namespace": "namespace-fixture",
            "pod": "fixture.pod-19",
            "job": "kubelet",
            "metrics_path": "/metrics/resource",
            "container": "runtime",
            "pod_uid": "pod-fixture-34",
            "container_id": " Container-Fixture-52 ",
            "extra": "",
            "variant": "regular",
            "Variant": "distinct",
            "variant ": "padded",
            "étiquette": "välue",
        },
        "timestamps": timestamps,
        "values": values,
    });
    let mut series = decode_raw_export(fixture.to_string().as_bytes(), &selection).unwrap();
    assert_eq!(series.len(), 1);
    series.pop().unwrap()
}

#[test]
fn raw_series_borrows_the_name_and_all_sample_values_in_order() {
    let series = raw_series(json!([2899, 1001, 2111]), json!([0.0, -0.0, 3.25]));
    assert_eq!(series.name(), "fixture.pod-19");
    assert_eq!(series.metric(), SourceMetric::WorkingSet);
    let observed = series
        .samples()
        .iter()
        .map(|sample| (sample.timestamp_ms, sample.value.to_bits()))
        .collect::<Vec<_>>();
    assert_eq!(
        observed,
        [
            (1001, (-0.0_f64).to_bits()),
            (2111, 3.25_f64.to_bits()),
            (2899, 0.0_f64.to_bits()),
        ],
    );

    let empty = raw_series(json!([]), json!([]));
    assert_eq!(empty.name(), "fixture.pod-19");
    assert!(empty.samples().is_empty());
}

#[test]
fn raw_series_labels_preserve_exact_keys_values_and_absence() {
    let series = raw_series(json!([]), json!([]));
    for (key, expected) in [
        ("pod", Some("fixture.pod-19")),
        ("pod_uid", Some("pod-fixture-34")),
        ("container_id", Some(" Container-Fixture-52 ")),
        ("extra", Some("")),
        ("variant", Some("regular")),
        ("Variant", Some("distinct")),
        ("variant ", Some("padded")),
        ("étiquette", Some("välue")),
        ("VARIANT", None),
        (" variant", None),
        ("varian", None),
        ("variant!", None),
        ("e\u{301}tiquette", None),
        ("", None),
        ("zzzzzz", None),
    ] {
        assert_eq!(series.label(key), expected, "{key:?}");
    }
}
