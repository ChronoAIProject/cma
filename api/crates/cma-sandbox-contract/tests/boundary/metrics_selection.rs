use cma_sandbox_contract::sandbox_metrics::{
    selector, MetricsExportError, Selection, SourceMetric,
};

#[test]
fn metrics_selection_checks_each_scope_name_and_time_bound() {
    let names = [String::from("pod.first-1"), String::from("pod_second-2")];
    let selection = Selection {
        cluster: "cluster-fixture",
        namespace: "namespace-fixture",
        names: &names,
        metric: SourceMetric::CpuCounter,
        from: 17,
        to: 18,
    };
    let refused = Err(MetricsExportError::InvalidSelection);
    let short = "x".repeat(253);
    let long = "x".repeat(254);

    for (label, expected) in [
        ("a", Ok(())),
        ("-._09z", Ok(())),
        (short.as_str(), Ok(())),
        (long.as_str(), refused),
        ("", refused),
        ("Pod", refused),
        (" pod", refused),
        ("pod ", refused),
        ("pod|other", refused),
        ("pód", refused),
    ] {
        let variant = Selection {
            cluster: label,
            ..selection.clone()
        };
        assert_eq!(variant.validate(), expected, "cluster {label:?}");
        let variant = Selection {
            namespace: label,
            ..selection.clone()
        };
        assert_eq!(variant.validate(), expected, "namespace {label:?}");
        let names = [names[0].clone(), label.to_owned()];
        let variant = Selection {
            names: &names,
            ..selection.clone()
        };
        assert_eq!(variant.validate(), expected, "last name {label:?}");
        assert_eq!(
            selector(&variant).map(|_| ()),
            expected,
            "selector {label:?}"
        );
    }

    let mut repeated = vec!["pod-second".to_owned(); 101];
    for (count, expected) in [(0, refused), (1, Ok(())), (100, Ok(())), (101, refused)] {
        let variant = Selection {
            names: &repeated[..count],
            ..selection.clone()
        };
        assert_eq!(variant.validate(), expected, "{count} names");
    }
    repeated[99] = "bad*".to_owned();
    let last_invalid = Selection {
        names: &repeated[..100],
        ..selection.clone()
    };
    assert_eq!(last_invalid.validate(), refused);
    assert_eq!(
        selector(&last_invalid),
        Err(MetricsExportError::InvalidSelection)
    );

    for (from, to, expected) in [
        (17, 16, refused),
        (17, 17, refused),
        (17, 18, Ok(())),
        (17, 86_417, Ok(())),
        (17, 86_418, refused),
        (0, u64::MAX, refused),
        (u64::MAX - 86_400, u64::MAX, Ok(())),
        (u64::MAX - 86_401, u64::MAX, refused),
        (u64::MAX, 0, refused),
    ] {
        let variant = Selection {
            from,
            to,
            ..selection.clone()
        };
        assert_eq!(variant.validate(), expected, "{from} through {to}");
    }

    let volume = Selection {
        metric: SourceMetric::VolumeCapacity,
        ..selection
    };
    assert_eq!(
        selector(&volume).unwrap(),
        r#"kubelet_volume_stats_capacity_bytes{cluster="cluster-fixture",namespace="namespace-fixture",job="kubelet",metrics_path="/metrics",persistentvolumeclaim=~"^(?:pod\\.first-1|pod_second-2)$"}"#,
    );
}
