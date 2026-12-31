use cma_sandbox_contract::sandbox_metrics::{PhysicalSeries, Sample, SourceMetric};
use cma_usage::{
    allocated_stream_records::{hash, ResourceSnapshot},
    measured_export_records::MeasuredStream,
    measured_freeze::{
        freeze_measured_publication, MeasuredFreezeError, MeasuredFreezeSource, MeasuredManifest,
        MeasuredPublication,
    },
    sandbox_metrics::{Binding, BindingKind, ProofStatus},
    sandbox_usage_evidence::{ExpectedMinute, FrozenMeasuredMinute},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Input {
    stream: MeasuredStream,
    expected: ExpectedMinute,
    resource: ResourceSnapshot,
    bindings: Vec<Binding>,
    padding: String,
}

fn input() -> Input {
    Input {
        stream: MeasuredStream {
            id: "00000000-0000-4000-8000-000000000001".into(),
            source_stream: "00000000-0000-4000-8000-000000000002".into(),
            source_epoch: "00000000-0000-4000-8000-000000000003".into(),
            namespace: "example".into(),
            owner: "owner".into(),
            owner_issuer: "issuer".into(),
            sandbox_id: "sandbox".into(),
            capture_start: 60,
            tracking_started_at: 60,
            next_minute: 60,
            replay_minute: 60,
            replay_turn: false,
            sequence: 0,
            previous_digest: None,
        },
        expected: ExpectedMinute {
            sandbox_id: "sandbox".into(),
            owner: "owner".into(),
            bucket_start: 60,
            compute: vec![],
            home: vec![],
        },
        resource: ResourceSnapshot::default(),
        bindings: vec![],
        padding: String::new(),
    }
}

fn project(input: &Input) -> MeasuredFreezeSource<'_> {
    MeasuredFreezeSource {
        stream: &input.stream,
        minute: input.expected.bucket_start,
        expected: &input.expected,
        bindings: input.bindings.clone(),
        resource: &input.resource,
        hold: None,
        predecessor: None,
    }
}

fn freeze(
    input: Input,
    series: Vec<PhysicalSeries>,
) -> Result<MeasuredPublication<Input>, MeasuredFreezeError<()>> {
    freeze_measured_publication(input, series, true, project, |_, _, _| Ok(None))
}

#[test]
fn publication_keeps_the_original_manifest_fields_and_exact_encoded_limit() {
    #[derive(Serialize)]
    struct Manifest<'a> {
        version: u8,
        retained_from: Option<String>,
        input: &'a Input,
        frozen: &'a Option<FrozenMeasuredMinute>,
        hold: Option<String>,
        rejected_samples: Vec<PhysicalSeries>,
        rejected_sample_bits: Vec<Vec<[String; 2]>>,
    }

    let source = input();
    let publication = freeze(source.clone(), vec![]).unwrap();
    assert_eq!(
        publication.bytes,
        serde_json::to_vec(&Manifest {
            version: 1,
            retained_from: None,
            input: &source,
            frozen: &publication.manifest.frozen,
            hold: None,
            rejected_samples: vec![],
            rejected_sample_bits: vec![],
        })
        .unwrap(),
    );
    assert_eq!(publication.digest, hash(&publication.bytes));
    assert!(publication.result_digest.is_some());
    let restored: MeasuredManifest<Input> = serde_json::from_slice(&publication.bytes).unwrap();
    assert_eq!(serde_json::to_vec(&restored).unwrap(), publication.bytes);
    let mut invalid = serde_json::to_value(&restored).unwrap();
    invalid["unexpected"] = serde_json::json!(true);
    assert!(serde_json::from_value::<MeasuredManifest<Input>>(invalid).is_err());

    let mut maximum = source;
    maximum.padding = "x".repeat(4_194_304 - publication.bytes.len());
    assert_eq!(
        freeze(maximum.clone(), vec![]).unwrap().bytes.len(),
        4_194_304
    );
    maximum.padding.push('x');
    assert!(matches!(
        freeze(maximum, vec![]),
        Err(MeasuredFreezeError::ManifestBound)
    ));
}

#[test]
fn rejected_publication_preserves_the_original_sample_order_and_bits() {
    let mut source = input();
    source.bindings.push(Binding {
        id: "wrong-owner".into(),
        schema_version: 1,
        revision: 1,
        deployment: "example".into(),
        cluster: "example".into(),
        namespace: "example".into(),
        native_sandbox_uid: "native".into(),
        claim_uid: "claim".into(),
        sandbox_id: "sandbox".into(),
        owner_subject: "foreign".into(),
        pod_name: None,
        pod_uid: None,
        runtime_container_id: None,
        restart_count: None,
        runtime_generation: None,
        volume_name: "volume".into(),
        volume_uid: "volume-uid".into(),
        kind: BindingKind::Compute,
        cpu_limit_cores: None,
        memory_limit_bytes: None,
        valid_from: 60,
        valid_until: Some(120),
        observed_at: 120,
        proof_version: 1,
        proof_status: ProofStatus::Verified,
    });
    let mut series = vec![
        PhysicalSeries {
            metric: SourceMetric::CpuCounter,
            name: "z".into(),
            labels: Default::default(),
            samples: vec![Sample {
                at: 4.0,
                value: Some(-0.0),
            }],
        },
        PhysicalSeries {
            metric: SourceMetric::CpuCounter,
            name: "a".into(),
            labels: Default::default(),
            samples: vec![],
        },
    ];
    let publication = freeze_measured_publication(
        source.clone(),
        series.clone(),
        true,
        project,
        |_, _, _| -> Result<Option<String>, ()> { panic!("a held publication must not refresh") },
    )
    .unwrap();
    assert_eq!(
        publication.manifest.hold.as_deref(),
        Some("physical_attribution_conflict")
    );
    assert!(publication.manifest.frozen.is_none());
    assert!(publication.result_digest.is_none());
    assert_eq!(publication.manifest.rejected_samples, series);
    assert_eq!(
        publication.manifest.rejected_sample_bits,
        vec![
            vec![[
                "4010000000000000".to_string(),
                "8000000000000000".to_string()
            ]],
            vec![]
        ],
    );
    series[0].samples[0].value = None;
    assert!(matches!(
        freeze(source, series),
        Err(MeasuredFreezeError::InvalidInput)
    ));
}
