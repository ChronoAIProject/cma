use super::*;

#[test]
fn size_bounds_request_hashing_and_domain_separation_are_explicit() {
    let (request, raw) = custom(1024);
    let first = candidate(&request, &raw);
    let pretty =
        serde_json::to_vec_pretty(&serde_json::from_slice::<serde_json::Value>(&raw).unwrap())
            .unwrap();
    let second = candidate(&request, &pretty);
    assert_eq!(first.request_hash(), second.request_hash());
    assert_ne!(first.manifest.payload_hash, second.manifest.payload_hash); // exact source retained
    let too_large = vec![0; MAX_SOURCE_BYTES + 1];
    assert!(matches!(
        Candidate::prepare(
            &request,
            &fixture::routed(&request),
            &too_large,
            &fixture::keys(),
            fixture::NOW
        ),
        Err(AdmissionError::TooLarge)
    ));
    assert_ne!(first.admission_id(), first.manifest.chunk_id(0));
    let mut other = first.identity().clone();
    other.record_id = cmaeg_core::ids::RecordId::new("other-record").unwrap();
    assert_ne!(first.admission_id(), other.admission_id());
    other = first.identity().clone();
    other.event_id = fixture::event_id("other-event");
    assert_ne!(first.admission_id(), other.admission_id());
    assert!(codec::encode(&first.manifest).unwrap().len() < cmaeg_core::seal::MAX_BLOB_BYTES);
}

#[test]
fn request_hash_keeps_the_retained_canonical_wire_contract() {
    let request = fixture::request(
        fixture::targets,
        fixture::message("Unicode: café, \"quoted\""),
    );
    for source in [
        br#"{"z":[1,true,null],"a":{"b":"escaped\nvalue"}}"#.as_slice(),
        br#" { "a": {"b":"escaped\nvalue"}, "z": [1, true, null] } "#.as_slice(),
        b"non-json source".as_slice(),
        br#"[1.25,-4,0,"text"]"#.as_slice(),
    ] {
        let mut activity = serde_json::to_value(&request.activity).unwrap();
        let object = activity.as_object_mut().unwrap();
        object.remove("routing");
        object.remove("occurred_at");
        let canonical_source = match serde_json::from_slice::<serde_json::Value>(source) {
            Ok(value) => codec::canonical(&value).unwrap(),
            Err(_) => source.to_vec(),
        };
        let retained =
            codec::hash(&codec::canonical(&(activity, codec::hash(&canonical_source))).unwrap());
        assert_eq!(
            codec::request_hash(&request.activity, source).unwrap(),
            retained
        );
    }
}

#[test]
fn direct_manifest_and_chunk_encodings_match_retained_bytes() {
    for size in [0, 1, 1024, CHUNK_BYTES + 1] {
        let (request, raw) = custom(size);
        let candidate = candidate(&request, &raw);
        let manifest = &candidate.manifest;
        assert_eq!(
            codec::encode(manifest).unwrap(),
            codec::canonical(manifest).unwrap()
        );
        let payload = vec![b'x'; size];
        for (index, bytes) in payload.chunks(CHUNK_BYTES).enumerate() {
            let encoded = codec::chunk_bytes(manifest, index, bytes).unwrap();
            let value: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
            assert_eq!(encoded, codec::canonical(&value).unwrap());
        }
    }
}
