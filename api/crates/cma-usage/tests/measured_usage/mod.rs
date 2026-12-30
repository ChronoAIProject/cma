use cma_usage::sandbox_usage_evidence::{MeasuredMetric, MeasuredMinute, MeasuredQuality};
use cma_usage::usage_export::{
    measured::{
        input::MeasuredInput,
        keys, payload,
        records::{BindingProof, FactHead, MeasuredStream},
        replay::read_previous_evidence,
        MeasuredFormatError,
    },
    records::{hash, ResourceSnapshot},
    EvidenceError,
};
use mongodb::bson::{doc, DateTime};
use serde_json::json;

fn stream() -> MeasuredStream {
    MeasuredStream {
        id: "00000000-0000-4000-f000-000000000001".into(),
        source_stream: "00000000-0000-4000-0000-000000000002".into(),
        source_epoch: "00000000-0000-4000-8000-000000000003".into(),
        namespace: "s/é".into(),
        owner: "subject".into(),
        owner_issuer: "issuer".into(),
        sandbox_id: "sandbox".into(),
        capture_start: 120,
        tracking_started_at: 61,
        next_minute: 240,
        replay_minute: 180,
        sequence: 0,
        previous_digest: None,
        replay_turn: false,
    }
}

fn prepared() -> MeasuredInput {
    MeasuredInput {
        stream: stream(),
        minute: 120,
        replay: false,
        mapping_revision: 7,
        captures: vec![],
        bindings: vec![],
        bridges: vec![],
        expected: cma_usage::sandbox_usage_evidence::ExpectedMinute {
            sandbox_id: "sandbox".into(),
            owner: "subject".into(),
            bucket_start: 120,
            compute: vec![],
            home: vec![],
        },
        resource: ResourceSnapshot::default(),
        hold: None,
        predecessor: None,
        previous_evidence: None,
    }
}

#[test]
fn measured_publication_preserves_predecessor_and_hold() {
    let mut input = prepared();
    let initial = input.clone().freeze(vec![], true).unwrap();
    assert!(initial.manifest.hold.is_none());
    assert_eq!(initial.digest, hash(&initial.bytes));
    let head = FactHead {
        fact_id: initial.fact_id.clone(),
        revision: 1,
        event_id: initial.event_id.clone(),
        digest: "outbox-digest".into(),
        evidence_id: initial.digest,
        input_digest: initial.result_digest.unwrap(),
        resource: input.resource.clone(),
    };
    let mut foreign = input.stream.clone();
    foreign.source_epoch = "other-epoch".into();
    assert!(matches!(
        read_previous_evidence(&initial.bytes, &foreign, 120, &head),
        Err(MeasuredFormatError::Corrupt)
    ));
    assert!(matches!(
        read_previous_evidence(&initial.bytes, &input.stream, 180, &head),
        Err(MeasuredFormatError::Corrupt)
    ));
    let mut held_manifest = initial.manifest.clone();
    held_manifest.hold = Some("retained_hold".into());
    let held_bytes = serde_json::to_vec(&held_manifest).unwrap();
    let mut held_head = head.clone();
    held_head.evidence_id = hash(&held_bytes);
    assert!(matches!(
        read_previous_evidence(&held_bytes, &input.stream, 120, &held_head),
        Err(MeasuredFormatError::Corrupt)
    ));
    input.previous_evidence =
        Some(read_previous_evidence(&initial.bytes, &input.stream, 120, &head).unwrap());
    input.predecessor = Some(head);
    let incomplete = input.clone().freeze(vec![], false).unwrap();
    assert_eq!(
        incomplete.manifest.hold.as_deref(),
        Some("refresh_source_unavailable")
    );
    assert_eq!(incomplete.fact_id, initial.fact_id);
    assert_ne!(incomplete.event_id, initial.event_id);

    input.hold = Some("earlier_hold".into());
    let earlier = input.clone().freeze(vec![], false).unwrap();
    assert_eq!(earlier.manifest.hold.as_deref(), Some("earlier_hold"));
    input.resource.home_id = Some("different-home".into());
    let incompatible = input.clone().freeze(vec![], false).unwrap();
    assert_eq!(
        incompatible.manifest.hold.as_deref(),
        Some("immutable_resource_conflict")
    );
    input.predecessor.as_mut().unwrap().revision = i64::MAX as u64;
    assert!(matches!(
        input.freeze(vec![], false),
        Err(MeasuredFormatError::Corrupt)
    ));
}

fn home_binding() -> cma_usage::sandbox_metrics::Binding {
    serde_json::from_value(json!({
        "id":"binding","schema_version":1,"revision":4,"deployment":"deployment","cluster":"cluster",
        "namespace":"ns","native_sandbox_uid":"native","claim_uid":"claim","sandbox_id":"sandbox",
        "owner_subject":"subject","pod_name":null,"pod_uid":null,"runtime_container_id":null,
        "restart_count":null,"runtime_generation":null,"pvc_name":"pvc","pvc_uid":"volume","kind":"home",
        "cpu_limit_cores":null,"memory_limit_bytes":null,"valid_from":110,"valid_until":null,
        "observed_at":160,"proof_version":1,"proof_status":"verified"
    })).unwrap()
}

#[test]
fn measured_input_projects_verified_bridge_and_observation_range() {
    use cma_usage::sandbox_metrics::{ProofStatus, Range};

    let mut input = prepared();
    let binding = home_binding();
    let mut foreign = binding.clone();
    foreign.id = "foreign".into();
    foreign.owner_subject = "another-owner".into();
    input.bindings = vec![binding.clone(), foreign.clone()];
    let without_bridge = input.bindings();
    assert_eq!(without_bridge[0].proof_status, ProofStatus::Unattributed);
    assert_eq!(without_bridge[1], foreign);

    input.bridges.push(BindingProof {
        binding,
        resource: ResourceSnapshot::default(),
        verified_from: 120,
        verified_until: 190,
    });
    let segments = input.binding_segments();
    assert_eq!(segments[0].0, "binding");
    assert_eq!(segments[0].1.id, "binding/0000000000000078");
    assert_eq!(segments[0].1.range(u64::MAX), Range { from: 120, to: 160 });
    assert_eq!(segments[1].1, foreign);
    assert_eq!(input.range(), Range { from: 0, to: 300 });
}

#[test]
fn measured_inventory_bounds_use_typed_bson_ids() {
    let prefix = keys::prefix("stream", "s/é");
    assert_eq!(prefix, "stream/732fc3a9/");
    assert_eq!(
        keys::page(&prefix, None),
        Ok(doc! { "_id": {
            "$lt": { "measured_usage_v1": "stream/732fc3a90" },
            "$gte": { "measured_usage_v1": "stream/732fc3a9/" },
        }})
    );
    assert_eq!(
        keys::page(&prefix, Some("stream/732fc3a9/source")),
        Ok(doc! { "_id": {
            "$lt": { "measured_usage_v1": "stream/732fc3a90" },
            "$gt": { "measured_usage_v1": "stream/732fc3a9/source" },
        }})
    );
    for (prefix, cursor) in [
        ("stream/é/", None),
        ("stream/732fc3a9", None),
        ("stream/732fc3a9/", Some("stream/foreign/source")),
    ] {
        assert_eq!(
            keys::page(prefix, cursor),
            Err(MeasuredFormatError::Corrupt)
        );
    }
    assert_eq!(keys::key(&doc! {}), Err(MeasuredFormatError::Unavailable));
    assert_eq!(
        keys::key(&doc! { "_id": {} }),
        Err(MeasuredFormatError::Corrupt)
    );
    assert_eq!(
        keys::key(&doc! { "_id": {"foreign": "source"} }),
        Err(MeasuredFormatError::Unavailable)
    );
}

#[test]
fn measured_stream_preserves_record_and_replay_bounds() {
    let stream = stream();
    let stored = stream.document().unwrap();
    assert_eq!(
        stored.get_document("_id").unwrap(),
        &doc! {
            "measured_usage_v1": "stream/732fc3a9/00000000-0000-4000-0000-000000000002"
        }
    );
    assert_eq!(stored.get_i64("document_schema_version").unwrap(), 1);
    assert_eq!(stored.get_str("lease_holder").unwrap(), "");
    assert_eq!(stored.get_i64("lease_generation").unwrap(), 0);
    assert_eq!(
        stored.get_datetime("lease_until").unwrap(),
        &DateTime::from_millis(0)
    );
    assert_eq!(MeasuredStream::read(&stored), Ok(stream.clone()));

    let mut wrong_key = stored.clone();
    wrong_key.insert("_id", keys::id("stream/foreign"));
    assert_eq!(
        MeasuredStream::read(&wrong_key),
        Err(MeasuredFormatError::Corrupt)
    );
    let mut missing_key = stored.clone();
    missing_key.remove("_id");
    assert_eq!(
        MeasuredStream::read(&missing_key),
        Err(MeasuredFormatError::Unavailable)
    );
    let mut wrong_schema = stored;
    wrong_schema.insert("document_schema_version", 2_i64);
    assert_eq!(
        MeasuredStream::read(&wrong_schema),
        Err(MeasuredFormatError::Record(EvidenceError::Corrupt))
    );

    for invalid in [
        MeasuredStream {
            replay_minute: 241,
            ..stream.clone()
        },
        MeasuredStream {
            replay_minute: 60,
            ..stream.clone()
        },
        MeasuredStream {
            sequence: 1,
            ..stream.clone()
        },
        MeasuredStream {
            sequence: 1,
            previous_digest: Some("A".repeat(64)),
            ..stream.clone()
        },
    ] {
        assert_eq!(
            MeasuredStream::read(&invalid.document().unwrap()),
            Err(MeasuredFormatError::Corrupt)
        );
    }
    let next = MeasuredStream {
        sequence: 1,
        previous_digest: Some("a".repeat(64)),
        ..stream
    };
    assert_eq!(MeasuredStream::read(&next.document().unwrap()), Ok(next));
}

#[test]
fn measured_event_preserves_payload_and_time_bounds() {
    let mut stream = stream();
    assert_eq!(
        payload::event(&stream, 120, "event", "source", 179),
        Err(MeasuredFormatError::Corrupt)
    );
    let event = payload::event(&stream, 120, "event", "source", 181).unwrap();
    assert_eq!(
        event,
        json!({
            "schema_version": 1, "producer_namespace": "s/é", "stream_id": stream.id,
            "event_id": "event", "sequence": "1", "previous_event_digest": null,
            "owner_ref": {"issuer": "issuer", "subject": "subject", "kind": "unresolved"},
            "sandbox_id": "sandbox", "source_epoch": stream.source_epoch, "basis": "measured",
            "metric_definition_version": "measured-v1", "algorithm_version": "binding-integral-half-even-v1",
            "source_refs": [{"kind": "measured_manifest", "id": "source", "revision": "1", "part": "0"}],
            "source_digest": "source", "observed_at_ms": "180000", "source_cutoff_ms": "180000",
            "produced_at_ms": "181000"
        })
    );
    assert_eq!(
        payload::open(event, &stream)["opening"],
        json!({
            "first_source": {"kind": "measured_manifest", "id": "source", "revision": "1", "part": "0"},
            "capture_start_ms": "120000", "tracking_started_at_ms": "61000", "complete_lifecycle": false,
            "historical_missing_ranges": [{"start_ms": "61000", "end_ms": "120000"}]
        })
    );
    stream.sequence = i64::MAX as u64;
    assert_eq!(
        payload::event(&stream, 120, "event", "source", 180),
        Err(MeasuredFormatError::Corrupt)
    );

    let metric = |quantity: Option<&str>| MeasuredMetric {
        quantity: quantity.map(str::to_owned),
        covered_binding_ms: "0".into(),
        expected_binding_ms: "60000".into(),
        quality: MeasuredQuality::Missing,
        missing_reason: Some("missing_source".into()),
    };
    let row = payload::fact(
        &MeasuredMinute {
            bucket_start: 120,
            compute_uptime_ms: 4000,
            retained_home_ms: 8000,
            metrics: [metric(None), metric(Some("18")), metric(Some("9"))],
        },
        &ResourceSnapshot::default(),
        "fact",
        7,
    );
    assert_eq!(row["evidence_revision"], "7");
    assert_eq!(row["start_ms"], "120000");
    assert_eq!(row["end_ms"], "180000");
    assert_eq!(
        row["quantities"],
        json!({
            "sandbox_cpu_core_nanoseconds_v1": null,
            "sandbox_memory_working_set_byte_milliseconds_v1": "18",
            "sandbox_disk_used_byte_milliseconds_v1": "9"
        })
    );
    assert_eq!(
        row["coverage"]["cpu"],
        json!({
            "covered_binding_ms": "0", "expected_binding_ms": "60000",
            "quality": "missing", "missing_reason": "missing_source"
        })
    );
}

#[test]
fn measured_repair_preserves_custody_and_predecessor() {
    use cma_usage::usage_export::measured::repair::MeasuredRepair;

    let input = prepared();
    let original = input.clone().freeze(vec![], true).unwrap();
    let mut request = MeasuredRepair {
        source_stream: input.stream.source_stream.clone(),
        minute: 120,
        evidence_digest: original.digest.clone(),
        predecessor_event: original.event_id.clone(),
    };
    let requested = format!(
        r#"{{"source_stream":"00000000-0000-4000-0000-000000000002","minute":120,"evidence_digest":"{}","predecessor_event":"{}"}}"#,
        original.digest, original.event_id
    );
    assert_eq!(serde_json::to_vec(&request).unwrap(), requested.as_bytes());
    assert_eq!(
        request.key(&input.stream.namespace).unwrap(),
        format!("repair/732fc3a9/{}", hash(requested.as_bytes()))
    );
    request.minute = 121;
    assert_eq!(
        request.key(&input.stream.namespace),
        Err(MeasuredFormatError::Corrupt)
    );
    request.minute = 120;
    let mut foreign = input.stream.clone();
    foreign.owner = "other".into();
    assert!(matches!(
        request.read_manifest(&foreign, &original.bytes),
        Err(MeasuredFormatError::Corrupt)
    ));
    assert!(matches!(
        request.read_manifest(&input.stream, b"changed retention"),
        Err(MeasuredFormatError::Corrupt)
    ));

    let head = FactHead {
        fact_id: original.fact_id.clone(),
        revision: 4,
        event_id: original.event_id.clone(),
        digest: "outbox".into(),
        evidence_id: original.digest.clone(),
        input_digest: original.result_digest.clone().unwrap(),
        resource: input.resource.clone(),
    };
    let mut changed = head.clone();
    changed.resource.home_id = Some("other".into());
    assert!(request
        .read_manifest(&input.stream, &original.bytes)
        .unwrap()
        .publication(changed)
        .unwrap()
        .is_none());
    let mut changed = head.clone();
    changed.event_id = "different-event".into();
    assert!(request
        .read_manifest(&input.stream, &original.bytes)
        .unwrap()
        .publication(changed)
        .unwrap()
        .is_none());

    let publication = request
        .read_manifest(&input.stream, &original.bytes)
        .unwrap()
        .publication(head.clone())
        .unwrap()
        .unwrap();
    assert_eq!(publication.fact_id, head.fact_id);
    assert_eq!(publication.result_digest, original.result_digest);
    assert_eq!(publication.manifest.input.predecessor, Some(head));
    assert_eq!(publication.manifest.retained_from, Some(original.digest));
    assert_eq!(publication.digest, hash(&publication.bytes));
}

#[test]
fn measured_preparation_preserves_input_custody() {
    use cma_usage::{
        sandbox_metrics::Range,
        usage_export::{
            measured::preparation::{measured_source_matches, MinutePreparation},
            records::{Captured, Stream},
        },
    };

    let mut stream = stream();
    let event = super::usage_compatibility::event();
    stream.owner = event.owner.as_str().into();
    stream.sandbox_id = event.sandbox_id.as_str().into();
    let source = Stream {
        id: stream.source_stream.clone(),
        source_epoch: stream.source_epoch.clone(),
        namespace: stream.namespace.clone(),
        owner: stream.owner.clone(),
        owner_issuer: stream.owner_issuer.clone(),
        sandbox_id: stream.sandbox_id.clone(),
        created_at: 59,
        tracking_started_at: 59,
        capture_start: 59,
        first_revision: 9,
        last_revision: 9,
        last_ended_at: 121,
        complete_lifecycle: false,
        sequence: 0,
        previous_digest: None,
        projected_revision: None,
        resource: ResourceSnapshot::default(),
    };
    let res = ResourceSnapshot {
        runtime_id: Some("runtime".into()),
        runtime_generation: Some(5),
        home_id: Some("home".into()),
        home_generation: Some("volume".into()),
    };
    let window = Range { from: 60, to: 120 };
    let entire = Captured {
        stream_id: source.id.clone(),
        source: event,
        previous_revision: None,
        source_gap: false,
        tracking_started_at: 59,
        complete_lifecycle: false,
        resource: res.clone(),
    };

    assert!(measured_source_matches(&source, &stream));
    let mut unrelated = source.clone();
    unrelated.source_epoch = "other-incarnation".into();
    assert!(!measured_source_matches(&unrelated, &stream));
    let mut foreign = entire.clone();
    foreign.stream_id = "foreign".into();
    assert!(matches!(
        MinutePreparation::from_captures(&stream, &source, window, &[foreign]),
        Err(MeasuredFormatError::Corrupt)
    ));
    let prepare = |captures: &[Captured]| {
        MinutePreparation::from_captures(&stream, &source, window, captures).unwrap()
    };
    let prepared = prepare(std::slice::from_ref(&entire));
    assert_eq!(prepared.expected.compute, [window]);
    assert_eq!(prepared.expected.home, [window]);
    assert_eq!(prepared.resource, res);
    assert_eq!(prepared.hold, None);

    let mut partial = entire.clone();
    partial.source.ended_at = 119;
    partial.source_gap = true;
    partial.resource.runtime_generation = None;
    assert_eq!(prepare(&[partial]).hold, Some("lifecycle_incomplete"));

    let mut first = entire.clone();
    first.source.ended_at = 90;
    let mut second = entire.clone();
    second.source.started_at = 90;
    second.resource.runtime_generation = None;
    let mixed = prepare(&[first, second]);
    assert_eq!(mixed.hold, Some("mixed_runtime_incarnations"));
    assert_eq!(mixed.resource, res);

    let mut stopped = entire;
    stopped.source.allocation.running = false;
    stopped.source.allocation.disk_gib = 0;
    let mut binding = home_binding();
    binding.sandbox_id = stream.sandbox_id.clone();
    binding.owner_subject = stream.owner.clone();
    let mut proof = BindingProof {
        binding: binding.clone(),
        resource: res.clone(),
        verified_from: window.from,
        verified_until: window.to,
    };
    let mut residual = prepare(std::slice::from_ref(&stopped));
    assert_eq!(residual.resource, ResourceSnapshot::default());
    assert!(residual.retain_bridge(std::slice::from_ref(&stopped), &binding, &proof));
    assert_eq!(residual.resource.home_generation.as_deref(), Some("volume"));
    assert!(residual.resource.runtime_generation.is_none());
    assert_eq!(residual.hold, None);

    proof.binding.volume_uid = "foreign-physical-id".into();
    let mut rejected = prepare(std::slice::from_ref(&stopped));
    assert!(!rejected.retain_bridge(&[stopped], &binding, &proof));
    assert_eq!(rejected.hold, Some("resource_attribution_conflict"));
    assert_eq!(rejected.resource.home_generation.as_deref(), Some("volume"));
}

#[test]
fn measured_delivery_index_keeps_exact_stream_custody() {
    use cma_usage::usage_export::measured::delivery_index::{
        delivery_document, delivery_page, delivery_prefix, DeliveryIndex,
    };

    let mut stream = stream();
    let prefix = delivery_prefix(&stream.namespace);
    let key = format!("{prefix}{}", stream.id);
    let row = delivery_document(&stream.namespace, &stream.id, &stream.source_stream);
    assert_eq!(
        row,
        doc! {
            "_id":{"measured_usage_v1":&key},
            "document_schema_version":1_i64,
            "stream_id":&stream.id,
            "source_stream":&stream.source_stream,
        }
    );
    assert_eq!(
        delivery_page(&prefix, ""),
        Ok(doc! {"_id":{"$lt":keys::id("delivery/732fc3a90"),"$gte":keys::id(&prefix)}})
    );
    assert_eq!(
        delivery_page(&prefix, &stream.id),
        Ok(doc! {"_id":{"$lt":keys::id("delivery/732fc3a90"),"$gt":keys::id(&key)}})
    );
    let decoded = DeliveryIndex::read(&row, &prefix).unwrap();
    assert_eq!(decoded.stream, stream.id);
    assert_eq!(decoded.source_stream, stream.source_stream);
    assert!(decoded.matches_stream(&stream));
    stream.id = "different".into();
    assert!(!decoded.matches_stream(&stream));

    let mut invalid = row.clone();
    invalid.insert("document_schema_version", 1_i32);
    invalid.insert("_id", 5);
    assert!(matches!(
        DeliveryIndex::read(&invalid, &prefix),
        Err(MeasuredFormatError::Corrupt)
    ));
    invalid.insert("document_schema_version", 1_i64);
    assert!(matches!(
        DeliveryIndex::read(&invalid, &prefix),
        Err(MeasuredFormatError::Unavailable)
    ));
    invalid.insert("_id", keys::id(&format!("{prefix}wrong")));
    assert!(matches!(
        DeliveryIndex::read(&invalid, &prefix),
        Err(MeasuredFormatError::Corrupt)
    ));
    invalid.remove("source_stream");
    assert!(matches!(
        DeliveryIndex::read(&invalid, &prefix),
        Err(MeasuredFormatError::Unavailable)
    ));
}

#[test]
fn measured_bridge_admits_only_the_bound_parent() {
    use cma_usage::{
        sandbox_metrics::BindingKind, usage_export::measured::bridge::bridge_binds_parent,
    };
    let mut binding = home_binding();
    let mut resource = ResourceSnapshot {
        home_generation: Some(binding.volume_uid.clone()),
        ..ResourceSnapshot::default()
    };
    assert!(bridge_binds_parent(
        &binding, "sandbox", "subject", &resource
    ));
    assert!(!bridge_binds_parent(
        &binding, "another", "subject", &resource
    ));
    assert!(!bridge_binds_parent(
        &binding, "sandbox", "another", &resource
    ));
    binding.kind = BindingKind::Compute;
    binding.runtime_generation = Some(4);
    assert!(!bridge_binds_parent(
        &binding, "sandbox", "subject", &resource
    ));
    resource.runtime_generation = Some(4);
    assert!(bridge_binds_parent(
        &binding, "sandbox", "subject", &resource
    ));
    resource.home_generation = None;
    assert!(!bridge_binds_parent(
        &binding, "sandbox", "subject", &resource
    ));
}

#[test]
fn measured_bridge_preserves_gap_and_generation() {
    use cma_usage::{
        sandbox_metrics::BindingKind,
        usage_export::{measured::bridge::prepare_bridge_write, records::decode},
    };
    let mut binding = home_binding();
    let resource = ResourceSnapshot {
        home_id: Some("home".into()),
        home_generation: Some(binding.volume_uid.clone()),
        runtime_generation: Some(4),
        ..ResourceSnapshot::default()
    };
    let first = prepare_bridge_write(&binding, resource.clone(), 100, None).unwrap();
    assert_eq!(first.id, keys::id("binding/binding/0000000000000064"));
    let mut previous: BindingProof = decode(&first.row).unwrap();
    previous.verified_until = 160;
    let mut next_resource = resource.clone();
    next_resource.runtime_generation = Some(5);
    let adjacent =
        prepare_bridge_write(&binding, next_resource.clone(), 250, Some(&previous)).unwrap();
    assert_eq!(adjacent.id, first.id);
    let row: BindingProof = decode(&adjacent.row).unwrap();
    assert_eq!((row.verified_from, row.verified_until), (100, 250));
    let distant = prepare_bridge_write(&binding, resource.clone(), 251, Some(&previous)).unwrap();
    assert_eq!(distant.id, keys::id("binding/binding/00000000000000fb"));
    assert!(matches!(
        prepare_bridge_write(&binding, resource.clone(), 159, Some(&previous)),
        Err(MeasuredFormatError::Corrupt)
    ));
    binding.kind = BindingKind::Compute;
    previous.binding.kind = BindingKind::Compute;
    assert!(matches!(
        prepare_bridge_write(&binding, next_resource, 250, Some(&previous)),
        Err(MeasuredFormatError::Corrupt)
    ));
    binding.owner_subject = "foreign".into();
    assert!(matches!(
        prepare_bridge_write(&binding, resource, 250, Some(&previous)),
        Err(MeasuredFormatError::Corrupt)
    ));
}

#[test]
fn measured_publication_chooses_effects_after_predecessor() {
    use cma_usage::usage_export::measured::publication_state::{
        publication_action, PublicationWrite,
    };

    let mut publication = prepared().freeze(vec![], true).unwrap();
    let proposed = publication_action(None, &publication, true).unwrap();
    assert!(proposed.retain_manifest);
    assert_eq!(proposed.write, PublicationWrite::Fact);

    let head = FactHead {
        fact_id: publication.fact_id.clone(),
        event_id: publication.event_id.clone(),
        revision: 1,
        digest: "outbox".into(),
        evidence_id: publication.digest.clone(),
        input_digest: publication.result_digest.clone().unwrap(),
        resource: ResourceSnapshot::default(),
    };
    assert!(publication_action(Some(&head), &publication, true).is_none());
    publication.manifest.input.predecessor = Some(head.clone());
    let mut foreign = head.clone();
    foreign.revision = 2;
    assert!(publication_action(Some(&foreign), &publication, true).is_none());
    let mut foreign = head.clone();
    foreign.resource.home_generation = Some("foreign".into());
    assert!(publication_action(Some(&foreign), &publication, true).is_none());
    let mut foreign = head.clone();
    foreign.evidence_id = "foreign".into();
    assert!(publication_action(Some(&foreign), &publication, true).is_none());
    let unchanged = publication_action(Some(&head), &publication, true).unwrap();
    assert!(!unchanged.retain_manifest);
    assert_eq!(unchanged.write, PublicationWrite::Unchanged);
    let repair = publication_action(Some(&head), &publication, false).unwrap();
    assert!(repair.retain_manifest);
    assert_eq!(repair.write, PublicationWrite::Unchanged);

    publication.manifest.hold = Some("fixture_hold".into());
    let held = publication_action(Some(&head), &publication, true).unwrap();
    assert!(held.retain_manifest);
    assert_eq!(held.write, PublicationWrite::Hold);
}

#[test]
fn measured_publication_preserves_replay_progress() {
    use cma_usage::usage_export::measured::publication_state::advance_positions;

    let mut stream = stream();
    let original = stream.clone();
    advance_positions(&mut stream, true, 180, 181);
    assert_eq!(
        (stream.next_minute, stream.replay_minute, stream.replay_turn),
        (240, 180, false)
    );
    advance_positions(&mut stream, true, 240, 2_592_180);
    assert_eq!(
        (stream.next_minute, stream.replay_minute, stream.replay_turn),
        (240, 180, false)
    );
    advance_positions(&mut stream, true, 300, 2_593_800);
    assert_eq!(
        (stream.next_minute, stream.replay_minute, stream.replay_turn),
        (240, 240, false)
    );
    advance_positions(&mut stream, false, 300, 2_593_800);
    assert_eq!(
        (stream.next_minute, stream.replay_minute, stream.replay_turn),
        (300, 240, true)
    );

    // Progress updates may only edit the three scheduling fields.
    stream.next_minute = original.next_minute;
    stream.replay_minute = original.replay_minute;
    stream.replay_turn = original.replay_turn;
    assert_eq!(stream, original);
}

#[test]
fn measured_publication_prepares_exact_retained_rows() {
    use cma_usage::usage_export::measured::publication_state::{
        hold_document, manifest_document, next_fact_revision, prepare_measured_append,
    };

    let mut publication = prepared().freeze(vec![], true).unwrap();
    let stream = publication.manifest.input.stream.clone();
    let (id, retained) = manifest_document(&publication);
    assert_eq!(id, format!("measured:{}:{}", stream.id, publication.digest));
    assert_eq!(retained.get_str("_id").unwrap(), id);
    assert_eq!(
        retained.get_str("source_digest").unwrap(),
        publication.digest
    );
    assert_eq!(
        retained.get_binary_generic("manifest").unwrap(),
        &publication.bytes
    );
    assert_eq!(retained.get_i64("document_schema_version").unwrap(), 1);

    publication.manifest.hold = Some("fixture_hold".into());
    let hold = hold_document(&stream, &publication).unwrap();
    assert_eq!(
        hold.get_document("_id").unwrap(),
        &keys::id(&keys::hold(&stream.id, 120))
    );
    assert_eq!(hold.get_i64("minute").unwrap(), 120);
    assert_eq!(hold.get_str("reason").unwrap(), "fixture_hold");

    let event = json!({"kind":"usage","event_id":publication.event_id});
    let retained = prepare_measured_append(&stream, &id, 0, &event).unwrap();
    assert_eq!(retained.sequence, 1);
    assert_eq!(retained.document.get_str("source_id").unwrap(), id.as_str());
    assert_eq!(
        retained.document.get_str("charge_disposition").unwrap(),
        "nonbillable_shadow"
    );
    assert_eq!(
        retained.document.get_binary_generic("payload").unwrap(),
        &serde_json_canonicalizer::to_vec(&event).unwrap()
    );
    assert_eq!(
        retained.document.get_str("digest").unwrap(),
        retained.digest
    );
    assert_eq!(next_fact_revision(None), Ok(1));

    let head = FactHead {
        fact_id: publication.fact_id,
        revision: i64::MAX as u64,
        event_id: publication.event_id,
        digest: retained.digest,
        evidence_id: publication.digest,
        input_digest: publication.result_digest.unwrap(),
        resource: ResourceSnapshot::default(),
    };
    assert_eq!(
        next_fact_revision(Some(&head)),
        Err(MeasuredFormatError::Corrupt)
    );
}

#[test]
fn measured_discovery_preserves_authority_and_start() {
    use cma_usage::usage_export::{
        measured::discovery::{
            authority_matches, discovery_full_page, initial_authority, initialize_stream,
            source_issuer_matches,
        },
        records::Stream,
    };

    let mut authority = initial_authority("namespace", "issuer", 61).unwrap();
    assert_eq!(authority.capture_start, 120);
    assert_eq!(authority.after, None);
    assert!(authority_matches(&authority, "namespace", "issuer"));
    assert!(!authority_matches(&authority, "other", "issuer"));
    assert!(!authority_matches(&authority, "namespace", "other"));
    authority.capture_start = 121;
    assert!(!authority_matches(&authority, "namespace", "issuer"));
    authority.capture_start = 120;
    assert!(matches!(
        initial_authority("namespace", "issuer", u64::MAX - 58),
        Err(MeasuredFormatError::Corrupt)
    ));
    assert!(!discovery_full_page(31));
    assert!(discovery_full_page(32));

    let source: Stream = serde_json::from_value(json!({
        "id":"00000000-0000-4000-8000-000000000001",
        "source_epoch":"00000000-0000-4000-8000-000000000002",
        "namespace":"namespace",
        "owner":"subject",
        "owner_issuer":"issuer",
        "sandbox_id":"sandbox",
        "created_at":61,
        "tracking_started_at":61,
        "capture_start":121,
        "first_revision":1,
        "last_revision":1,
        "last_ended_at":121,
        "complete_lifecycle":false,
        "sequence":0,
        "resource": ResourceSnapshot::default(),
    }))
    .unwrap();
    assert!(source_issuer_matches(&authority, &source));
    let mut foreign = source.clone();
    foreign.owner_issuer = "other".into();
    assert!(!source_issuer_matches(&authority, &foreign));
    let (after, stream) = initialize_stream(&authority, source.clone()).unwrap();
    assert_eq!(after, source.id);
    assert_eq!(stream.source_stream, source.id);
    assert_eq!(stream.source_epoch, source.source_epoch);
    assert_eq!(stream.owner, "subject");
    assert_eq!(stream.owner_issuer, "issuer");
    assert_eq!(stream.sandbox_id, "sandbox");
    assert_eq!(stream.tracking_started_at, 61);
    assert_eq!(
        (
            stream.capture_start,
            stream.next_minute,
            stream.replay_minute
        ),
        (180, 180, 180)
    );
    assert_eq!(stream.sequence, 0);
    assert!(!stream.replay_turn);
    assert_eq!(stream.previous_digest, None);
    assert_ne!(stream.id, stream.source_stream);
    assert_eq!(
        stream.id,
        initialize_stream(&authority, source).unwrap().1.id
    );
}

#[test]
fn measured_lease_preserves_exact_claim_and_fence() {
    use cma_usage::usage_export::measured::lease::{
        active_filter, claim_write, fence_write, measured_lease_fenced, measured_lease_scope,
        measured_lease_seconds, release_write,
    };

    let stream = stream();
    let key = "stream/732fc3a9/00000000-0000-4000-0000-000000000002";
    let id = doc! {"measured_usage_v1":key};
    let holder_type = doc! {"$eq":[{"$type":"$lease_holder"},"string"]};
    let generation_type = doc! {"$in":[{"$type":"$lease_generation"},["int","long"]]};
    let deadline_type = doc! {"$eq":[{"$type":"$lease_until"},"date"]};
    let expires = doc! {"$lte":["$lease_until","$$NOW"]};
    let active = doc! {"$gt":["$lease_until","$$NOW"]};
    let generation = doc! {"$add":["$lease_generation",1_i64]};

    let (claim, update) = claim_write(key, Some("$fixture-member"));
    assert_eq!(
        claim,
        doc! {
            "_id":&id,
            "lease_generation":{"$gte":0_i64,"$lt":9_223_372_036_854_775_807_i64},
            "$expr":{"$and":[&holder_type,&generation_type,&deadline_type,expires]},
        }
    );
    assert_eq!(
        update,
        vec![doc! {"$set":{
            "lease_holder":{"$literal":"$fixture-member"},"lease_generation":&generation,
            "lease_started_at":"$$NOW","lease_until":{"$add":["$$NOW",120_000_i64]},
        }}]
    );
    let (offline, update) = claim_write(key, None);
    assert_eq!(offline, claim);
    assert_eq!(
        update,
        vec![doc! {"$set":{
            "lease_holder":{"$toString":&generation},"lease_generation":generation,
            "lease_started_at":"$$NOW","lease_until":{"$add":["$$NOW",120_000_i64]},
        }}]
    );

    let filter = doc! {
        "_id":id,"lease_holder":"$fixture-member","lease_generation":7_i64,
        "$expr":{"$and":[holder_type,generation_type,deadline_type,active]},
    };
    assert_eq!(active_filter(&stream, "$fixture-member", 7), filter);
    assert_eq!(
        release_write(),
        doc! {"$set":{"lease_until":DateTime::from_millis(0)}}
    );
    let (fence, update) = fence_write(&stream, "$fixture-member", 7).unwrap();
    let mut expected = filter;
    expected.insert("record", doc! {
        "id":"00000000-0000-4000-f000-000000000001",
        "source_stream":"00000000-0000-4000-0000-000000000002",
        "source_epoch":"00000000-0000-4000-8000-000000000003",
        "namespace":"s/é","owner":"subject","owner_issuer":"issuer","sandbox_id":"sandbox",
        "capture_start":120_i64,"tracking_started_at":61_i64,"next_minute":240_i64,"replay_minute":180_i64,
        "replay_turn":false,"sequence":0_i64,"previous_digest":mongodb::bson::Bson::Null,
    });
    assert_eq!(fence, expected);
    assert_eq!(update, doc! {"$inc":{"publication_fence":1_i64}});

    assert!(measured_lease_scope(key, "stream/732fc3a9/"));
    assert!(!measured_lease_scope(key, "stream/732fc3aa/"));
    assert_eq!(measured_lease_seconds(-1000), None);
    assert_eq!(measured_lease_seconds(-999), Some(0));
    assert_eq!(measured_lease_seconds(1_999), Some(1));
    assert_eq!(
        measured_lease_seconds(i64::MAX),
        Some(9_223_372_036_854_775)
    );
    assert!(!measured_lease_fenced(0));
    assert!(measured_lease_fenced(1));
    assert!(!measured_lease_fenced(2));
}

#[test]
fn measured_rebuild_preserves_retained_authority() {
    use cma_usage::usage_export::{
        completeness::MinuteOutcome,
        measured::completeness_rebuild::{
            due_filter, due_target, head_allows, outcome_delay, read_manifest, rebuild_key,
            retry_fields,
        },
    };

    let input = prepared();
    let mut publication = input.clone().freeze(vec![], true).unwrap();
    assert!(publication.manifest.hold.is_none());
    let mut head = FactHead {
        fact_id: publication.fact_id.clone(),
        revision: 3,
        event_id: publication.event_id.clone(),
        digest: "event-digest".into(),
        evidence_id: publication.digest.clone(),
        input_digest: publication.result_digest.clone().unwrap(),
        resource: input.resource.clone(),
    };
    let source = "00000000-0000-4000-0000-000000000002";
    let id = doc! {"usage_completeness_rebuild_v1":"9359f3bb2efa7aabd0264fb67fb1d99f91871778e9b887179d6b2debaa251ec6/00000000-0000-4000-0000-000000000002/0000000000000078"};
    assert_eq!(rebuild_key("namespace", source, 120), id);
    assert_eq!(
        due_filter("namespace", DateTime::from_millis(2000)),
        doc! {
            "_id": {
                "$gte":{"usage_completeness_rebuild_v1":"9359f3bb2efa7aabd0264fb67fb1d99f91871778e9b887179d6b2debaa251ec6/"},
                "$lt":{"usage_completeness_rebuild_v1":"9359f3bb2efa7aabd0264fb67fb1d99f91871778e9b887179d6b2debaa251ec60"},
            },
            "due_at":{"$lte":DateTime::from_millis(2000)},
        }
    );
    let mut fields = retry_fields(source, 120, &head).unwrap();
    assert_eq!(fields.get_i64("document_schema_version").unwrap(), 1);
    let stored_head = fields.get_document("head").unwrap();
    assert_eq!(stored_head.get_i64("revision").unwrap(), 3);
    assert_eq!(stored_head.get_str("digest").unwrap(), "event-digest");
    fields.insert("_id", id.clone());
    assert_eq!(
        due_target("namespace", &fields),
        Ok((source.into(), 120, id))
    );
    assert_eq!(
        due_target("other", &fields),
        Err(MeasuredFormatError::Corrupt)
    );
    fields.insert("minute", 121_i64);
    assert_eq!(
        due_target("namespace", &fields),
        Err(MeasuredFormatError::Corrupt)
    );
    fields.insert("minute", -60_i64);
    assert_eq!(
        due_target("namespace", &fields),
        Err(MeasuredFormatError::Unavailable)
    );

    assert!(head_allows(&head, &head));
    let mut successor = head.clone();
    successor.event_id = "new-event".into();
    assert!(!head_allows(&head, &successor));
    successor.revision = 4;
    assert!(head_allows(&head, &successor));
    successor.fact_id = "another-fact".into();
    assert!(!head_allows(&head, &successor));
    assert_eq!(
        outcome_delay(MinuteOutcome::Retry("refresh_hold_pending")),
        Some(60_000)
    );
    assert_eq!(outcome_delay(MinuteOutcome::Held("binding_pending")), None);
    assert_eq!(outcome_delay(MinuteOutcome::Staged), None);

    let stream = &input.stream;
    let retained = read_manifest(stream, 120, &head, &publication.bytes).unwrap();
    assert_eq!(retained.input.minute, 120);
    assert!(matches!(
        read_manifest(stream, 121, &head, &publication.bytes),
        Err(MeasuredFormatError::Corrupt)
    ));
    head.input_digest = "different-input".into();
    assert!(matches!(
        read_manifest(stream, 120, &head, &publication.bytes),
        Err(MeasuredFormatError::Corrupt)
    ));
    head.input_digest = publication.result_digest.unwrap();
    publication.manifest.hold = Some("refresh_hold_pending".into());
    let held = serde_json::to_vec(&publication.manifest).unwrap();
    head.evidence_id = hash(&held);
    assert!(matches!(
        read_manifest(stream, 120, &head, &held),
        Err(MeasuredFormatError::Corrupt)
    ));
}

#[test]
fn measured_completeness_preserves_source_scope_and_newer_holds() {
    use cma_usage::usage_export::measured_completeness_rules::{
        measured_completeness_subject, measured_newer_mapping_hold, MeasuredCompletenessSubject,
    };
    let expected = || MeasuredCompletenessSubject {
        epoch: "epoch",
        owner: "owner",
        sandbox: "sandbox",
    };
    assert!(measured_completeness_subject(expected(), expected()));
    assert!(!measured_completeness_subject(
        MeasuredCompletenessSubject {
            owner: "other",
            ..expected()
        },
        expected(),
    ));
    assert!(!measured_completeness_subject(
        MeasuredCompletenessSubject {
            sandbox: "other",
            ..expected()
        },
        expected(),
    ));
    assert!(measured_newer_mapping_hold(true, Some(8), 7));
    assert!(!measured_newer_mapping_hold(true, Some(7), 7));
    assert!(!measured_newer_mapping_hold(false, Some(8), 7));
    assert!(!measured_newer_mapping_hold(true, None, 7));
    assert!(!measured_newer_mapping_hold(true, Some(u64::MAX), -1));
}

#[test]
fn measured_residual_intervals_preserve_containment_and_adjacency() {
    use cma_usage::{sandbox_metrics::Range, usage_export::measured::residual::residual_ranges};
    let span = |from, to| Range { from, to };
    let physical = [span(50, 85), span(80, 101), span(107, 125)];
    let existing = [span(70, 76), span(90, 94), span(111, 112)];
    assert_eq!(
        residual_ranges(&physical, &existing, span(60, 120)),
        [
            span(60, 70),
            span(76, 90),
            span(94, 101),
            span(107, 111),
            span(112, 120)
        ],
    );
    assert!(residual_ranges(&physical, &existing, span(120, 120)).is_empty());
    assert!(residual_ranges(&[], &existing, span(60, 120)).is_empty());
}

#[test]
fn measured_quality_keeps_its_wire_names() {
    for (quality, wire) in [
        (MeasuredQuality::Observed, "observed"),
        (MeasuredQuality::Partial, "partial"),
        (MeasuredQuality::Missing, "missing"),
        (MeasuredQuality::Estimated, "estimated"),
    ] {
        assert_eq!(serde_json::to_value(quality).unwrap(), json!(wire));
        assert_eq!(
            serde_json::from_value::<MeasuredQuality>(json!(wire)).unwrap(),
            quality,
        );
    }
    assert!(serde_json::from_value::<MeasuredQuality>(json!("unknown")).is_err());
}

#[test]
fn measured_contribution_coverage_preserves_wire_quality() {
    use cma_usage::{
        completeness_contract::Coverage,
        usage_export::measured_completeness_rules::measured_contribution_coverage,
    };
    for (quality, wire, expected) in [
        (
            MeasuredQuality::Observed,
            "observed",
            Coverage::ObservedZero,
        ),
        (MeasuredQuality::Partial, "partial", Coverage::Partial),
        (MeasuredQuality::Missing, "missing", Coverage::Missing),
        (MeasuredQuality::Estimated, "estimated", Coverage::Estimated),
    ] {
        assert_eq!(serde_json::to_value(quality).unwrap(), json!(wire));
        assert_eq!(
            serde_json::from_value::<MeasuredQuality>(json!(wire)).unwrap(),
            quality
        );
        assert_eq!(measured_contribution_coverage(quality, Some("0")), expected);
    }
    for quantity in [None, Some("00"), Some("0.0"), Some("1")] {
        assert_eq!(
            measured_contribution_coverage(MeasuredQuality::Observed, quantity),
            Coverage::Observed,
        );
    }
    assert!(serde_json::from_value::<MeasuredQuality>(json!("unknown")).is_err());
}

#[test]
fn measured_contribution_resource_preserves_incarnation() {
    use cma_usage::{
        completeness_contract::{Dimension, Resource},
        sandbox_metrics::BindingKind,
        usage_export::measured::resource::contribution_resource,
    };

    let snapshot = ResourceSnapshot {
        runtime_id: Some("pod".into()),
        runtime_generation: Some(17),
        home_id: Some("volume".into()),
        home_generation: Some("g-9".into()),
    };
    for dimension in [Dimension::Cpu, Dimension::Memory] {
        assert_eq!(
            contribution_resource(&snapshot, dimension),
            (
                BindingKind::Compute,
                Some(Resource {
                    id: "pod".into(),
                    generation: "17".into()
                })
            ),
        );
    }
    assert_eq!(
        contribution_resource(&snapshot, Dimension::Disk),
        (
            BindingKind::Home,
            Some(Resource {
                id: "volume".into(),
                generation: "g-9".into()
            })
        ),
    );
    let no_generation = ResourceSnapshot {
        home_generation: None,
        ..snapshot
    };
    assert_eq!(
        contribution_resource(&no_generation, Dimension::Disk),
        (BindingKind::Home, None)
    );
}

#[test]
fn measured_timeline_keeps_count_revision_and_digest_priority() {
    use cma_usage::{
        completeness_contract::{Interval, LifecycleSlice, Number},
        usage_export::{
            measured::timeline::{check_timeline, MeasuredTimelineChange},
            records::Captured,
        },
    };
    let capture = Captured {
        stream_id: "source".into(),
        source: super::usage_compatibility::event(),
        previous_revision: None,
        source_gap: false,
        tracking_started_at: 59,
        complete_lifecycle: true,
        resource: ResourceSnapshot::default(),
    };
    let mut retained = LifecycleSlice {
        interval: Interval {
            start_ms: Number(60_000),
            end_ms: Number(120_000),
        },
        source_revision: Number(capture.source.revision),
        source_digest: hash(&serde_json::to_vec(&capture).unwrap()),
        compute: None,
        home: None,
    };
    let captures = std::slice::from_ref(&capture);
    assert!(check_timeline(std::slice::from_ref(&retained), captures)
        .unwrap()
        .is_none());
    assert!(matches!(
        check_timeline(&[], captures).unwrap(),
        Some(MeasuredTimelineChange::Count),
    ));
    retained.source_revision = Number(capture.source.revision + 1);
    assert!(matches!(
        check_timeline(std::slice::from_ref(&retained), captures).unwrap(),
        Some(MeasuredTimelineChange::Source),
    ));
    retained.source_revision = Number(capture.source.revision);
    retained.source_digest.push('0');
    assert!(matches!(
        check_timeline(std::slice::from_ref(&retained), captures).unwrap(),
        Some(MeasuredTimelineChange::Source),
    ));
}

#[test]
fn measured_binding_authority_preserves_its_wire_tags() {
    use cma_usage::sandbox_metrics::{BindingKind, ProofStatus};

    for (kind, wire) in [
        (BindingKind::Compute, "compute"),
        (BindingKind::Home, "home"),
    ] {
        assert_eq!(serde_json::to_value(kind).unwrap(), json!(wire));
        assert_eq!(
            serde_json::from_value::<BindingKind>(json!(wire)).unwrap(),
            kind
        );
    }
    for (status, wire) in [
        (ProofStatus::Verified, "verified"),
        (ProofStatus::Unattributed, "unattributed"),
    ] {
        assert_eq!(serde_json::to_value(status).unwrap(), json!(wire));
        assert_eq!(
            serde_json::from_value::<ProofStatus>(json!(wire)).unwrap(),
            status
        );
    }
}

#[test]
fn measured_contribution_bindings_preserve_scope_and_support() {
    use cma_usage::{
        completeness_contract::Number,
        sandbox_metrics::{BindingKind, ProofStatus, Range},
        usage_export::measured::contribution_bindings::{
            contribution_binding_ranges, contribution_binding_revisions,
        },
    };

    let mut input = prepared();
    let binding = home_binding();
    let mut unverified = binding.clone();
    unverified.id = "unverified".into();
    unverified.revision = 2;
    unverified.proof_status = ProofStatus::Unattributed;
    let mut foreign = binding.clone();
    foreign.id = "foreign".into();
    foreign.revision = 9;
    foreign.owner_subject = "another-owner".into();
    let mut compute = binding.clone();
    compute.id = "compute".into();
    compute.revision = 7;
    compute.kind = BindingKind::Compute;
    let mut repeated = binding.clone();
    repeated.id = "repeated".into();
    input.bindings = vec![binding.clone(), foreign, unverified, repeated, compute];
    input.bridges.push(BindingProof {
        binding,
        resource: ResourceSnapshot::default(),
        verified_from: 120,
        verified_until: 155,
    });

    assert_eq!(
        contribution_binding_revisions(&input, BindingKind::Home, "sandbox", "subject"),
        [Number(2), Number(4)],
    );
    assert_eq!(
        contribution_binding_ranges(
            &input,
            BindingKind::Home,
            "sandbox",
            "subject",
            Range { from: 122, to: 180 },
        ),
        [Range { from: 122, to: 155 }],
    );
    assert!(contribution_binding_ranges(
        &input,
        BindingKind::Home,
        "sandbox",
        "subject",
        Range { from: 155, to: 180 },
    )
    .is_empty());
}

#[test]
fn measured_extent_requires_exact_decimal_and_unsigned_bounds() {
    use cma_usage::{
        sandbox_metrics::Range, usage_export::measured::residual::measured_extent_matches,
    };

    let existing = [Range { from: 60, to: 75 }];
    let residual = [Range { from: 90, to: 100 }, Range { from: 120, to: 120 }];
    assert_eq!(
        measured_extent_matches(&existing, &residual, "25000"),
        Some(true)
    );
    assert_eq!(
        measured_extent_matches(&existing, &residual, "025000"),
        Some(false)
    );
    assert_eq!(
        measured_extent_matches(&existing, &residual, "25001"),
        Some(false)
    );
    assert_eq!(measured_extent_matches(&[], &[], "0"), Some(true));
    let last = [Range {
        from: 0,
        to: 18_446_744_073_709_551,
    }];
    assert_eq!(
        measured_extent_matches(&last, &[], "18446744073709551000"),
        Some(true)
    );
    let overflow = [Range {
        from: 0,
        to: 18_446_744_073_709_552,
    }];
    assert_eq!(measured_extent_matches(&overflow, &[], "0"), None);
}

#[test]
fn measured_staging_preserves_statement_coordinates() {
    use cma_usage::{
        completeness_contract::{Basis, FactRef, Number, Position, Statement},
        usage_export::{
            measured::statement::measured_statement,
            measured_completeness_rules::measured_hold_coordinates,
        },
    };
    let bytes = include_bytes!("../fixtures/cma_minute_completeness_v1/full-minute.canonical.json");
    let prior = Statement::from_value(serde_json::from_slice(bytes).unwrap()).unwrap();
    assert!(measured_hold_coordinates(None, -1).unwrap().is_none());
    assert!(matches!(
        measured_hold_coordinates(Some("binding_rejected"), -1),
        Err(EvidenceError::Corrupt)
    ));
    let hold = measured_hold_coordinates(Some("binding_rejected"), 7)
        .unwrap()
        .unwrap();
    assert_eq!(hold.reason, "binding_rejected");
    assert_eq!(hold.mapping_revision, 7);

    let mut measured = stream();
    measured.sequence = 9;
    measured.previous_digest = Some("retained-digest".into());
    let head = FactHead {
        fact_id: "measured-fact".into(),
        revision: 12,
        event_id: "measured-event".into(),
        digest: "event-digest".into(),
        evidence_id: "evidence".into(),
        input_digest: "input".into(),
        resource: ResourceSnapshot::default(),
    };
    let contributions = prior.contributions.clone();
    let final_statement =
        measured_statement(prior.clone(), contributions.clone(), &measured, &head, 7).unwrap();
    let mut positions = prior.positions.clone();
    positions.push(Position {
        basis: Basis::Measured,
        stream_id: measured.id.clone(),
        sequence: Number(9),
        digest: "retained-digest".into(),
    });
    assert_eq!(final_statement.positions, positions);
    assert_eq!(
        final_statement.facts,
        [FactRef {
            stream_id: measured.id.clone(),
            fact_id: "measured-fact".into(),
            event_id: "measured-event".into(),
            event_digest: "event-digest".into(),
            evidence_revision: Number(12),
        }]
    );
    assert_eq!(final_statement.basis, Basis::Measured);
    assert_eq!(final_statement.measured_mapping_revision, Some(Number(7)));
    assert!(final_statement.producer_hold.is_none());
    assert_eq!(final_statement.timeline, prior.timeline);
    assert_eq!(final_statement.contributions, contributions);
    measured.previous_digest = None;
    assert!(matches!(
        measured_statement(prior, contributions, &measured, &head, 7),
        Err(EvidenceError::Corrupt)
    ));
}

#[test]
fn measured_contributions_preserve_refusal_order() {
    use cma_usage::{
        completeness_contract::{
            Contribution, ContributionKind, Coverage, Dimension, Interval, Number, Resource,
        },
        usage_export::measured::contributions::{measured_contributions, ContributionError},
    };

    let mut input = prepared();
    let binding = home_binding();
    input.bindings = vec![binding.clone()];
    input.bridges = vec![BindingProof {
        binding,
        resource: ResourceSnapshot::default(),
        verified_from: 120,
        verified_until: 155,
    }];
    let make_metric = |expected: &str| MeasuredMetric {
        quantity: Some("8".into()),
        covered_binding_ms: expected.into(),
        expected_binding_ms: expected.into(),
        quality: MeasuredQuality::Observed,
        missing_reason: None,
    };
    let mut fact = MeasuredMinute {
        bucket_start: 120,
        compute_uptime_ms: 0,
        retained_home_ms: 35_000,
        metrics: [make_metric("0"), make_metric("0"), make_metric("34999")],
    };
    let foreign = Contribution {
        dimension: Dimension::Disk,
        resource: Resource {
            id: "other".into(),
            generation: "old".into(),
        },
        interval: Interval {
            start_ms: Number(120_000),
            end_ms: Number(121_000),
        },
        kind: ContributionKind::Lifecycle,
        binding_revisions: Vec::new(),
        facts: Vec::new(),
        coverage: Coverage::Observed,
    };
    assert_eq!(
        measured_contributions(&input, &input.stream, &fact, "fact", vec![foreign]),
        Err(ContributionError::MixedResource),
    );
    assert_eq!(
        measured_contributions(&input, &input.stream, &fact, "fact", vec![]),
        Err(ContributionError::ExtentMismatch),
    );
    fact.metrics[2].expected_binding_ms = "35000".into();
    assert_eq!(
        measured_contributions(&input, &input.stream, &fact, "fact", vec![]),
        Err(ContributionError::MissingResource),
    );

    input.resource.home_id = Some("volume".into());
    input.resource.home_generation = Some("generation".into());
    let lifecycle = Contribution {
        dimension: Dimension::Disk,
        resource: Resource {
            id: "volume".into(),
            generation: "generation".into(),
        },
        interval: Interval {
            start_ms: Number(120_000),
            end_ms: Number(125_000),
        },
        kind: ContributionKind::Lifecycle,
        binding_revisions: vec![Number(1)],
        facts: vec!["allocated-fact".into()],
        coverage: Coverage::Missing,
    };
    assert_eq!(
        measured_contributions(
            &input,
            &input.stream,
            &fact,
            "fact",
            vec![lifecycle.clone()]
        )
        .unwrap(),
        [
            Contribution {
                binding_revisions: vec![Number(4)],
                facts: vec!["fact".into()],
                coverage: Coverage::Observed,
                ..lifecycle.clone()
            },
            Contribution {
                interval: Interval {
                    start_ms: Number(125_000),
                    end_ms: Number(155_000),
                },
                kind: ContributionKind::Residual,
                binding_revisions: vec![Number(4)],
                facts: vec!["fact".into()],
                coverage: Coverage::Observed,
                ..lifecycle.clone()
            }
        ],
    );

    let oversized = Contribution {
        interval: Interval {
            start_ms: Number(0),
            end_ms: Number(u64::MAX),
        },
        ..lifecycle
    };
    assert_eq!(
        measured_contributions(
            &input,
            &input.stream,
            &fact,
            "fact",
            vec![oversized.clone(), oversized]
        ),
        Err(ContributionError::ExtentOverflow),
    );
}
