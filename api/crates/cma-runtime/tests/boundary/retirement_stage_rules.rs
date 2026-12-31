use cma_runtime::mutation_subject::MutationSubject;
use cma_runtime::retirement_stage_rules::*;

#[test]
fn retirement_artifact_contract() {
    assert!(artifact_directory_created(0));
    assert!(!artifact_directory_created(-1));
    let digest = [b'a'; 64];
    let summary = Summary {
        format: b"runtime-ledger-retirement-archive-v1",
        admission: b"retirement_held",
        writer_exclusion: b"unproved",
        source_mutated: false,
        source_deactivated: false,
        apply_authority: false,
        plan_sha256: &digest,
        database_sha256: &digest,
        archived_records: 7,
        archived_bytes: 64,
        candidate_groups: 3,
        journal_files: 5,
        authority_files: 2,
    };
    assert!(retirement_summary_allowed(summary, 7, 64));
    assert!(!retirement_summary_allowed(summary, 6, 64));
    assert!(!retirement_summary_allowed(summary, 7, 63));
    assert!(!retirement_summary_allowed(
        Summary {
            apply_authority: true,
            ..summary
        },
        7,
        64,
    ));
    assert!(!retirement_summary_allowed(
        Summary {
            journal_files: u64::MAX,
            ..summary
        },
        7,
        64,
    ));
    let ready = b"runtime-ledger-retirement-archive-ready-v1";
    assert!(retirement_ready_headers(b"same", b"same", ready));
    assert!(!retirement_ready_headers(b"same", b"other", ready));
    assert!(!retirement_ready_headers(b"same", b"same", b"archive"));
    assert!(retirement_private_directory(0o40700, 3, 3));
    assert!(!retirement_private_directory(0o40770, 3, 3));
    assert!(!retirement_private_directory(0o40700, 3, 4));

    let names: [Option<&[u8]>; 3] = [
        Some(b"database"),
        Some(b"observation.json"),
        Some(b"ready.json"),
    ];
    assert!(artifact_directory_allowed(
        ArtifactDirectory::Envelope,
        3,
        names
    ));
    assert!(!artifact_directory_allowed(
        ArtifactDirectory::Envelope,
        4,
        names
    ));
    assert!(!artifact_directory_allowed(
        ArtifactDirectory::Database,
        3,
        names
    ));
    assert!(!artifact_directory_allowed(
        ArtifactDirectory::Envelope,
        3,
        [names[1], names[0], names[2]],
    ));
    let held = ArtifactFileIdentity {
        device: 2,
        inode: 3,
        bytes: 4096,
        mode: 0o100400,
        links: 1,
        modified: (17, 5),
        changed: (17, 7),
    };
    assert!(artifact_file_unchanged(held, held));
    assert!(!artifact_file_unchanged(
        held,
        ArtifactFileIdentity {
            changed: (17, 8),
            ..held
        },
    ));
    assert!(artifact_canonical_id(b"a", Some(b"a")));
    assert!(!artifact_canonical_id(b"A", Some(b"a")));
    assert!(!artifact_canonical_id(b"a", None));
    assert!(artifact_sealed_file(0o100400, 1));
    assert!(!artifact_sealed_file(0o100400, 2));
    assert!(!artifact_sealed_file(0o100600, 1));
    assert!(artifact_file_length_allowed(
        ArtifactSizedFile::WriterLock,
        0,
        4096
    ));
    assert!(!artifact_file_length_allowed(
        ArtifactSizedFile::WriterLock,
        4096,
        4096
    ));
    assert!(artifact_file_length_allowed(
        ArtifactSizedFile::EmergencyReserve,
        4096,
        4096
    ));
    assert!(!artifact_file_length_allowed(
        ArtifactSizedFile::EmergencyReserve,
        0,
        4096
    ));
}

#[test]
fn retirement_stage_contract() {
    assert!(matches!(
        stage_after_fill::<u64, u64>(Ok((17, 18, 3))),
        StageFill::Finish((17, 18, 3))
    ));
    assert!(matches!(
        stage_after_fill::<u64, u64>(Err(19)),
        StageFill::Abort(19)
    ));
    assert_eq!(stage_process_total(4, true), Some(5));
    assert_eq!(stage_process_total(u64::MAX, false), Some(u64::MAX));
    assert_eq!(stage_process_total(u64::MAX, true), None);
    assert_eq!(retirement_receipt_total(3, 20, false, 2, 43), Some((5, 63)));
    assert_eq!(retirement_receipt_total(3, 20, true, 2, 43), None);
    assert_eq!(retirement_receipt_total(u64::MAX, 20, false, 1, 43), None);
    assert_eq!(retirement_receipt_total(3, u64::MAX, false, 2, 1), None);
    assert_eq!(retirement_source_kind(SourceKind::Journal), 1);
    assert_eq!(retirement_source_kind(SourceKind::Authority), 2);
    assert_eq!(retirement_source_kind(SourceKind::Workspace), 0);
    assert_eq!(retirement_source(SourceKind::Journal, false), Some(1));
    assert_eq!(retirement_source(SourceKind::Journal, true), None);
    assert_eq!(retirement_source(SourceKind::Ownership, false), None);
    assert_eq!(stage_generation(17, 0), 17);
    assert_eq!(stage_generation(17, 22), 22);

    let identity = [(2, 3), (2, 4)];
    assert!(stage_database_pair_unchanged(identity, identity));
    assert!(!stage_database_pair_unchanged(
        identity,
        [identity[1], identity[0]]
    ));
    assert_eq!(stage_remaining_bytes(65_536, 65_536), Some(0));
    assert_eq!(stage_remaining_bytes(65_536, 65_537), None);
    let parent: &[&[u8]] = &[b"/", b"backup"];
    let child: &[&[u8]] = &[b"/", b"backup", b"output"];
    let sibling: &[&[u8]] = &[b"/", b"backups"];
    assert!(artifact_paths_overlap(parent, child));
    assert!(artifact_paths_overlap(child, parent));
    assert!(!artifact_paths_overlap(parent, sibling));
    let open = MutationSubject::OpenAgent {
        agent: "a",
        cwd: "/work",
        home: "/agents/a",
    };
    let close = MutationSubject::CloseAgent { agent: "a" };
    assert!(staged_process_record(open, b"agent:open:v1"));
    assert!(staged_process_record(close, b"agent:close:v2"));
    assert!(!staged_process_record(close, b"agent:close:v1"));
    assert!(!staged_process_record(
        MutationSubject::RemoveAgentHome { agent: "a" },
        b"agent:close:v2"
    ));
    assert_eq!(
        manifest_capacity_error(ManifestWriteError::FileTooLarge, u64::MAX),
        Some(18_446_744_073_709_551_616)
    );
    assert_eq!(
        manifest_capacity_error(ManifestWriteError::Other, 1024),
        None
    );
    assert_eq!(
        retirement_close_result::<u64, u64>(Err(11), Err(13)),
        Err(11)
    );
    assert_eq!(retirement_close_result::<u64, u64>(Ok(7), Err(13)), Err(13));
    assert_eq!(retirement_close_result::<u64, u64>(Ok(7), Ok(())), Ok(7));
    assert_eq!(
        retirement_identity_fields(b"plan", b"observation"),
        [
            b"chrono.runtime.ledger.retirement.archive.v1\0".as_slice(),
            b"plan",
            b"observation"
        ],
    );
}
