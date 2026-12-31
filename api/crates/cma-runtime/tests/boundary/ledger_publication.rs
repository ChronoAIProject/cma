use cma_runtime::ledger_publication::{
    conversion_intent_paths, conversion_manifest, conversion_recovery, publication_barrier,
    publication_consumption, publication_digest, publication_entry, publication_layout,
    ConversionManifestStep, ConversionRecovery, PublicationBarrier, PublicationStep,
};

#[test]
fn one_existing_database_selects_the_original_manifest_observation() {
    use PublicationStep::{Hold, InspectDatabase, InspectTemporary};
    assert!(matches!(
        publication_layout(true, false, false, "stage", "live"),
        InspectTemporary("stage")
    ));
    assert!(matches!(
        publication_layout(false, true, true, "stage", "live"),
        InspectTemporary("live")
    ));
    assert!(matches!(
        publication_layout(false, false, true, "stage", "live"),
        InspectDatabase("live")
    ));
    for (staged, committed, published) in [
        (true, false, true),
        (false, false, false),
        (true, true, false),
    ] {
        assert!(matches!(
            publication_layout(staged, committed, published, "stage", "live"),
            Hold
        ));
    }
}

#[test]
fn publication_entry_requires_a_literal_allowed_name() {
    assert!(publication_entry(
        b"binding.json",
        &["legacy", "binding.json"]
    ));
    assert!(!publication_entry(b"binding.json.tmp", &["binding.json"]));
    assert!(!publication_entry(&[0xff], &["binding.json"]));
    assert!(!publication_entry(b"binding.json", &[]));
}

#[test]
fn consumption_requires_original_intent_bytes() {
    assert_eq!(
        publication_consumption("intent", b"original", b"original"),
        Some("intent")
    );
    assert_eq!(
        publication_consumption("intent", b"origin", b"original"),
        None
    );
    assert_eq!(
        publication_consumption("intent", b"different", b"original"),
        None
    );
}

#[test]
fn conversion_restores_only_a_strict_prefix() {
    use ConversionManifestStep::{Hold, Keep, RestorePrefix};
    assert!(matches!(conversion_manifest(b"target", b"target"), Keep));
    assert!(matches!(conversion_manifest(b"", b"target"), RestorePrefix));
    assert!(matches!(
        conversion_manifest(b"tar", b"target"),
        RestorePrefix
    ));
    assert!(matches!(
        conversion_manifest(b"target-extra", b"target"),
        Hold
    ));
    assert!(matches!(conversion_manifest(b"different", b"target"), Hold));
}

#[test]
fn committed_publication_requires_every_barrier() {
    use PublicationBarrier::{AwaitPublication, HoldMissing, VerifyExisting};
    assert!(matches!(publication_barrier(true, true), VerifyExisting));
    assert!(matches!(publication_barrier(true, false), VerifyExisting));
    assert!(matches!(publication_barrier(false, true), HoldMissing));
    assert!(matches!(
        publication_barrier(false, false),
        AwaitPublication
    ));
}

#[test]
fn retained_digest_requires_exact_readback() {
    assert!(publication_digest(None, None));
    assert!(publication_digest(Some(b"digest"), Some(b"digest")));
    assert!(!publication_digest(Some(b"digest"), Some(b"diges")));
    assert!(!publication_digest(Some(b"digest"), Some(b"foobar")));
    assert!(!publication_digest(Some(b"digest"), None));
}

#[test]
fn conversion_recovers_only_the_three_original_layouts() {
    use ConversionRecovery::{Hold, InspectTemporary, VerifyPredecessor};
    for retired in [false, true] {
        for staged in [false, true] {
            for live in [false, true] {
                for committed in [false, true] {
                    let manifest: &[u8] = if committed { b"target" } else { b"source" };
                    let plan = conversion_recovery(
                        retired, staged, live, "old", "stage", "live", manifest, b"target",
                    );
                    match (retired, staged, live, committed, plan) {
                        (false, true, true, false, VerifyPredecessor(paths)) => {
                            assert_eq!((paths.source, paths.target), ("live", "stage"));
                            assert_eq!(paths.retire_source_to, Some("old"));
                            assert_eq!(paths.publish_target_to, Some("live"));
                        }
                        (true, true, false, false, VerifyPredecessor(paths)) => {
                            assert_eq!((paths.source, paths.target), ("old", "stage"));
                            assert_eq!(paths.retire_source_to, None);
                            assert_eq!(paths.publish_target_to, Some("live"));
                        }
                        (true, false, true, false, VerifyPredecessor(paths)) => {
                            assert_eq!((paths.source, paths.target), ("old", "live"));
                            assert_eq!(paths.retire_source_to, None);
                            assert_eq!(paths.publish_target_to, None);
                        }
                        (true, false, true, true, InspectTemporary { source, target }) => {
                            assert_eq!((source, target), ("old", "live"));
                        }
                        (true, false, true, _, _)
                        | (false, true, true, false, _)
                        | (true, true, false, false, _) => panic!("required recovery plan refused"),
                        (_, _, _, _, Hold) => {}
                        _ => panic!("inconsistent conversion layout admitted"),
                    }
                }
            }
        }
    }
}

#[test]
fn published_conversion_intent_cannot_be_replaced() {
    assert_eq!(
        conversion_intent_paths(true, "temporary", "published"),
        None
    );
    assert_eq!(
        conversion_intent_paths(false, "temporary", "published"),
        Some(("temporary", "published")),
    );
}
