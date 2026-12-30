use cma_sandbox_adapter::{
    sandbox_metrics::{selector, Selection, SourceMetric},
    AdapterError,
};

#[test]
fn metrics_selection_checks_each_scope_name_and_time_bound() {
    let names = [String::from("pod.first-1"), String::from("pod_second-2")];
    let selection = Selection {
        cluster: "cluster-fixture".into(),
        namespace: "namespace-fixture".into(),
        names: names.to_vec(),
        metric: SourceMetric::CpuCounter,
        from: 17,
        to: 18,
    };
    let refused = Err(AdapterError::Rejected(
        "invalid bounded monitoring selection".into(),
    ));
    let short = "x".repeat(253);
    let long = "x".repeat(254);

    for (label, expected) in [
        ("a", Ok(())),
        ("-._09z", Ok(())),
        (short.as_str(), Ok(())),
        (long.as_str(), refused.clone()),
        ("", refused.clone()),
        ("Pod", refused.clone()),
        (" pod", refused.clone()),
        ("pod ", refused.clone()),
        ("pod|other", refused.clone()),
        ("pód", refused.clone()),
    ] {
        let variant = Selection {
            cluster: label.to_owned(),
            ..selection.clone()
        };
        assert_eq!(variant.validate(), expected, "cluster {label:?}");
        let variant = Selection {
            namespace: label.to_owned(),
            ..selection.clone()
        };
        assert_eq!(variant.validate(), expected, "namespace {label:?}");
        let names = [names[0].clone(), label.to_owned()];
        let variant = Selection {
            names: names.to_vec(),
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
    for (count, expected) in [
        (0, refused.clone()),
        (1, Ok(())),
        (100, Ok(())),
        (101, refused.clone()),
    ] {
        let variant = Selection {
            names: repeated[..count].to_vec(),
            ..selection.clone()
        };
        assert_eq!(variant.validate(), expected, "{count} names");
    }
    repeated[99] = "bad*".to_owned();
    let last_invalid = Selection {
        names: repeated[..100].to_vec(),
        ..selection.clone()
    };
    assert_eq!(last_invalid.validate(), refused);
    assert_eq!(
        selector(&last_invalid),
        Err(AdapterError::Rejected(
            "invalid bounded monitoring selection".into()
        ))
    );

    for (from, to, expected) in [
        (17, 16, refused.clone()),
        (17, 17, refused.clone()),
        (17, 18, Ok(())),
        (17, 86_417, Ok(())),
        (17, 86_418, refused.clone()),
        (0, u64::MAX, refused.clone()),
        (u64::MAX - 86_400, u64::MAX, Ok(())),
        (u64::MAX - 86_401, u64::MAX, refused.clone()),
        (u64::MAX, 0, refused.clone()),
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
