use cma_sandbox_contract::home_snapshot_authority::*;

#[test]
fn capture_needs_a_number_and_two_exact_coordinates() {
    assert!(snapshot_capture(1, "capture", "class"));
    assert!(snapshot_capture(u64::MAX, &"a".repeat(253), "a b"));
    assert!(!snapshot_capture(0, "capture", "class"));
    for invalid in ["", " for", "class\t", "a\u{009f}b", &"a".repeat(254), &"é".repeat(127)] {
        assert!(!snapshot_capture(1, invalid, "class"));
        assert!(!snapshot_capture(1, "capture", invalid));
    }
}

#[test]
fn receipt_must_bind_the_exact_capture_and_storage() {
    let expected = ("id", "digest");
    assert!(snapshot_receipt(expected, expected, "ref", "gen"));
    assert!(!snapshot_receipt(("other", "digest"), expected, "ref", "gen"));
    assert!(!snapshot_receipt(("id", "other"), expected, "ref", "gen"));
    assert!(!snapshot_receipt(expected, expected, "ref", "gen "));
    assert!(!snapshot_receipt(expected, expected, &"x".repeat(254), "gen"));
}

#[test]
fn capture_timestamp_precedes_readiness_and_generation() {
    use ExportStep::*;
    assert_eq!(snapshot_export(ExportObservation::Capture(None)), Invalid);
    assert_eq!(snapshot_export(ExportObservation::Capture(Some("original"))), Parse("original"));
    for (timestamp, ready, generation, expected) in [
        (false, true, 1, Invalid), (true, false, 1, Invalid),
        (true, true, 0, Invalid), (true, true, 1, ValidateRoster),
    ] {
        assert_eq!(snapshot_export(ExportObservation::Parsed { timestamp, ready, generation }), expected);
    }
}

#[test]
fn agent_names_keep_the_original_ascii_limits() {
    assert!(snapshot_agent(b"a.b_C-9"));
    assert!(snapshot_agent(&[b'x'; 64]));
    assert!(!snapshot_agent(&[b'x'; 65]));
    for invalid in ["", ".a", "a/b", "a b", "é", "a\0b"] {
        assert!(!snapshot_agent(invalid.as_bytes()));
    }
}

#[test]
fn a_roster_is_ordered_and_both_axes_are_distinct() {
    assert!(snapshot_roster(&[]));
    assert!(snapshot_roster(&[("a", "z"), ("ab", "y"), ("b", "a")]));
    assert!(!snapshot_roster(&[("a", "x"), ("a", "y")]));
    assert!(!snapshot_roster(&[("a", "x"), ("b", "y"), ("c", "x")]));
    assert!(!snapshot_roster(&[("ab", "x"), ("a", "y")]));
    assert!(!snapshot_roster(&[("a", "x"), ("b", "y\n")]));
    let valid = "é".repeat(128);
    assert!(snapshot_roster(&[("a", &valid)]));
    assert!(!snapshot_roster(&[("a", &format!("{valid}z"))]));
    let identities: Vec<_> = (0..=256).map(|i| (format!("a{i:03}"), format!("c{i}"))).collect();
    let rows: Vec<_> = identities.iter().map(|(id, conversation)| (id.as_str(), conversation.as_str())).collect();
    assert!(snapshot_roster(&rows[..256]));
    assert!(!snapshot_roster(&rows));
}

#[test]
fn each_destination_keeps_its_own_digest_width() {
    use HistoricalName::*;
    let hash = "0123456789abcdef".repeat(4);
    let archive = format!("home-{hash}.cma");
    let pod = format!("cma-export-{}", &hash[..48]);
    let view = format!("cma-view-{}", &hash[..52]);
    for (kind, name) in [(Archive, &archive), (ExportPod, &pod), (SnapshotView, &view)] {
        assert!(snapshot_name(kind, hash.as_bytes(), name.as_bytes()));
        assert!(!snapshot_name(kind, hash.as_bytes(), format!("{name}a").as_bytes()));
        assert!(!snapshot_name(kind, &hash.as_bytes()[..63], name.as_bytes()));
        assert!(!snapshot_name(kind, hash.as_bytes(), name.replace('0', "f").as_bytes()));
    }
    assert!(!snapshot_name(ExportPod, hash.as_bytes(), view.as_bytes()));
    assert!(!snapshot_name(SnapshotView, hash.as_bytes(), pod.as_bytes()));
}

#[test]
fn archives_bind_the_original_request_epoch_and_byte_limit() {
    let digest = "a".repeat(64);
    let reference = format!("home-{digest}.cma");
    let archive = ExportArchive {
        stored_request: "same", computed_request: "same", snapshot_epoch: 3, archive_epoch: 3,
        resumed: true, archive_digest: &digest, reference: &reference, bytes: 17 * 1024 * 1024 * 1024,
    };
    assert!(snapshot_archive(archive));
    assert!(snapshot_archive(ExportArchive { bytes: 1, ..archive }));
    for refusal in [
        ExportArchive { stored_request: "stale", ..archive },
        ExportArchive { archive_epoch: 4, ..archive },
        ExportArchive { resumed: false, ..archive },
        ExportArchive { archive_digest: "bad", ..archive },
        ExportArchive { reference: "wrong", ..archive },
        ExportArchive { bytes: 0, ..archive },
        ExportArchive { bytes: archive.bytes + 1, ..archive },
    ] {
        assert!(!snapshot_archive(refusal));
    }
}

#[test]
fn each_archived_row_matches_the_original_in_order() {
    let digest = "f".repeat(64);
    let requested = [("a", "first"), ("b", "second")];
    let first = ConversationArchive { identity: requested[0], digest: &digest };
    let second = ConversationArchive { identity: requested[1], digest: &digest };
    assert!(snapshot_archive_roster(&requested, &[first, second]));
    assert!(snapshot_archive_roster(&[], &[]));
    assert!(!snapshot_archive_roster(&requested, &[second, first]));
    assert!(!snapshot_archive_roster(&requested, &[first]));
    assert!(!snapshot_archive_roster(&requested, &[first, ConversationArchive { digest: "a", ..second }]));
    assert!(!snapshot_archive_roster(&requested, &[first, ConversationArchive { identity: ("b", "other"), ..second }]));
}

#[test]
fn a_snapshot_view_cannot_reuse_the_original_home() {
    use SnapshotDestination::*;
    let hash = "a".repeat(64);
    let view = format!("cma-view-{}", &hash[..52]);
    let pod = format!("cma-export-{}", &hash[..48]);
    assert!(snapshot_destination(SnapshotView { source_volume: "original" }, &hash, &hash, &view, "v1"));
    assert!(!snapshot_destination(SnapshotView { source_volume: &view }, &hash, &hash, &view, "v1"));
    assert!(snapshot_destination(ExportPod, &hash, &hash, &pod, "v1"));
    assert!(!snapshot_destination(ExportPod, "short", &hash, &pod, "v1"));
    assert!(!snapshot_destination(ExportPod, &hash, &hash, &pod, "v1 "));
    assert!(!snapshot_destination(ExportPod, &hash, &hash, &view, "v1"));
}

#[test]
fn only_numbered_attempts_can_run() {
    assert!(!snapshot_attempt(0));
    assert!(snapshot_attempt(1));
    assert!(snapshot_attempt(u64::MAX));
}

#[test]
fn export_images_require_a_pinned_repository_and_lowercase_hash() {
    let hash = "f".repeat(64);
    for repository in ["a", "registry:443/team/name-v1_2", &"a".repeat(512)] {
        assert!(snapshot_image(format!("{repository}@sha256:{hash}").as_bytes()));
    }
    for repository in ["", "bad name", "a@b", "a@sha256:bad", &"x".repeat(513)] {
        assert!(!snapshot_image(format!("{repository}@sha256:{hash}").as_bytes()));
    }
    for digest in ["", &hash[..63], &hash.to_uppercase(), &format!("{hash}a")] {
        assert!(!snapshot_image(format!("a@sha256:{digest}").as_bytes()));
    }
    assert!(!snapshot_image(format!("a@sha257:{hash}").as_bytes()));
}

#[test]
fn unsuccessful_serialization_cannot_supply_hash_input() {
    assert_eq!(snapshot_encoded::<_, u8>(Ok(vec![1u8, 2, 3])), Some(vec![1, 2, 3]));
    assert_eq!(snapshot_encoded::<Vec<u8>, _>(Err(3u8)), None);
}
