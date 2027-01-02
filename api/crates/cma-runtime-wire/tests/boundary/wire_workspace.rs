use cma_runtime_wire::runtime_ledger_collection::{
    CollectionGroup, CollectionRequest, LedgerCandidatePageV1,
};
use cma_runtime_wire::runtime_ledger_maintenance::{
    LedgerBindingArtifactV1, LedgerBindingRefusal, LedgerBindingV1, LedgerSourceFormatV1,
};
use cma_runtime_wire::runtime_ledger_retirement::{
    ledger_retired_agent_key, ledger_retired_worktree_key,
};
use cma_runtime_wire::workspace::{
    public_repository_archive_url, WorkspaceRemoveRequest, WorkspaceRequest, WorkspaceSetupRequest,
    WorkspaceSource, WorktreeRef, WorktreeRequest,
};

#[test]
fn workspace_legacy_digest_frames_are_literal() {
    let url = "https://github.com/example/project";
    let cases = [
        (
            WorkspaceSource::Init,
            "74b599549afe7f59210aeddd15155bf3d46ad8682d4737aaa107c7ed567f5147",
        ),
        (
            WorkspaceSource::Clone {
                url: url.into(),
                reference: Some("main".into()),
            },
            "da22ba123f8e7146c020a1e250b3d919ad55f91e774eb2cde491da8612558ff4",
        ),
        (
            WorkspaceSource::RepositorySnapshot {
                url: url.into(),
                reference: None,
            },
            "bd27554742205b8daf27f13319ca537ea5c41e70f6df248e63719979deb33bd4",
        ),
        (
            WorkspaceSource::PublicRepositorySnapshot {
                url: url.into(),
                commit: "a".repeat(40),
            },
            "d6b0ec02bf1fb04ce2bd4e4a6805edd7fa35c0f6e46100e71082001deb00b5a7",
        ),
    ];
    for (source, digest) in cases {
        let request = WorkspaceRequest::new("op", "workspace", "répo", source.clone());
        assert_eq!(request.source, source);
        assert_eq!(request.operation_id, "op");
        assert_eq!(request.workspace_id, "workspace");
        assert_eq!(request.name, "répo");
        assert_eq!(request.clone_depth, 50);
        assert!(request.repository_connection_id.is_none());
        assert_eq!(request.request_sha256, digest);
        assert!(request.has_valid_sha256());
        let mut changed = request.clone();
        changed.request_sha256 = "different".into();
        assert!(!changed.has_valid_sha256());
        changed = request.clone();
        changed.operation_id = "another-op".into();
        assert!(changed.has_valid_sha256());
    }
    let request = WorkspaceRequest::new("op", "workspace", "répo", WorkspaceSource::Init);
    assert_eq!(
        request
            .clone()
            .with_repository_connection(Some("connection".into()))
            .request_sha256,
        "35bb0b32d04ecbcb2a78b25389935c841dcf89cc375eeac92e92c9d0de54ce13"
    );
    assert_eq!(
        request
            .with_repository_connection(Some(String::new()))
            .request_sha256,
        "0a05877d43354682311104a20308804372c436853f53a9778ece340b89c6935a"
    );
    let setup = WorkspaceSetupRequest::new(
        "op",
        "workspace",
        "répo",
        vec!["echo one".into(), "echo deux".into()],
    );
    assert_eq!(
        (
            setup.timeout_seconds,
            setup.total_timeout_seconds,
            setup.output_limit_bytes
        ),
        (600, 1800, 32768)
    );
    assert_eq!(
        setup.request_sha256,
        "c6565c0e940c4cbbd4ee411b8dbbf4d23c1c545cdda593de15f49a5cdbaa1bad"
    );
    assert!(setup.has_valid_sha256());
    let bounded = WorkspaceSetupRequest::bounded("op", "workspace", "répo", vec![], 19, 23);
    assert_eq!(
        (
            bounded.timeout_seconds,
            bounded.total_timeout_seconds,
            bounded.output_limit_bytes
        ),
        (19, 1800, 23)
    );
    let explicit =
        WorkspaceSetupRequest::with_timeouts("op", "workspace", "répo", vec![], 19, 31, 23);
    assert_eq!(
        (
            explicit.timeout_seconds,
            explicit.total_timeout_seconds,
            explicit.output_limit_bytes
        ),
        (19, 31, 23)
    );
    let remove = WorkspaceRemoveRequest::new("op", "workspace", "répo");
    assert_eq!(
        remove.request_sha256,
        "9f5b464171e0093bdb3f9fc579abd459570c497e1f1ed6090826d0da606de40d"
    );
    assert!(remove.has_valid_sha256());
    let add = WorktreeRequest::new(
        "op",
        "repo",
        "agent-a",
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    );
    let remove = WorktreeRef::new("op", "repo", "agent-a");
    assert_eq!(
        add.request_sha256,
        "117178debf0682a9fec50ca2c56644fa61d96e36ca79e60c49dc65d11a95bc2c"
    );
    assert_eq!(
        remove.request_sha256,
        "fb82cad8a2d55198865c44caf4ecc9aebac4a86ea1070e13c564347f688189e7"
    );
    assert!(add.has_valid_sha256() && remove.has_valid_sha256());
}

#[test]
fn archive_url_accepts_only_exact_component_and_commit_boundaries() {
    let commit = "a".repeat(40);
    let part = "x".repeat(100);
    let repo = format!("https://github.com/{part}/name-_.git");
    assert_eq!(
        public_repository_archive_url(&repo, &commit)
            .unwrap()
            .as_str(),
        format!("https://codeload.github.com/{part}/name-_.git/zip/{commit}")
    );
    for repo in [
        "https://github.com/./name".to_owned(),
        "https://github.com/name/..".to_owned(),
        "https://github.com/a/b/c".to_owned(),
        "https://github.com/a/répo".to_owned(),
        format!("https://github.com/{}x/name", part),
    ] {
        assert!(public_repository_archive_url(&repo, &commit).is_none());
    }
    for commit in [
        "A".repeat(40),
        "f".repeat(39),
        "z".repeat(40),
        "f".repeat(41),
    ] {
        assert!(public_repository_archive_url("https://github.com/a/b", &commit).is_none());
    }
}

fn binding() -> LedgerBindingV1 {
    LedgerBindingV1 {
        format: "runtime-ledger-binding-v1".into(),
        sandbox_id: "sandbox".into(),
        home_identity: "a".repeat(43),
        generation: 9,
        boot_id: "b".repeat(32),
        roots_sha256: "c".repeat(64),
        source_format: LedgerSourceFormatV1::V2,
        archive_id: "00000000-0000-0000-0000-000000000001".into(),
        maintenance_id: "maintenance".into(),
        maintenance_epoch: 11,
        sandbox_revision: 7,
        candidate_sha256: "d".repeat(64),
        recovery_sha256: "e".repeat(64),
        exclusion_receipt_sha256: "f".repeat(64),
    }
}
#[test]
fn ledger_length_prefixed_identities_are_literal() {
    let binding = binding();
    assert_eq!(
        binding.binding_sha256().unwrap(),
        "85ce9c95f971e3c9c84a4a926ac2f64b7e84704172e77f12998891d6c5dd2e4d"
    );
    assert_eq!(
        ledger_retired_agent_key("ag"),
        "6cba6826aba12bd0a7dd2b1c937f66eb119de03283e2e9a729c607a2da06cd1a"
    );
    assert_eq!(
        ledger_retired_worktree_key("w", "t"),
        "6df61e4fb9653761624e321250e4d3c7958ba84f0d2848976fc66588214aa7dc"
    );
    let agent = CollectionGroup::Agent {
        agent_id: "ag".into(),
    };
    let worktree = CollectionGroup::Worktree {
        workspace: "w".into(),
        name: "t".into(),
    };
    let request = CollectionRequest {
        format: "runtime-ledger-authority-request-v1".into(),
        operation_id: "00000000-0000-0000-0000-000000000002".into(),
        binding,
        active_revision: 13,
        page_sha256: "1".repeat(64),
        groups: vec![agent, worktree],
    };
    assert!(request.validate());
    assert_eq!(
        request.fingerprint().unwrap(),
        "1870be36391875db966bb181f27581264da4eb4fc475771818cdcc9454aa97a8"
    );
    let mut reversed = request.clone();
    reversed.groups.reverse();
    assert!(!reversed.validate());
    assert!(reversed.fingerprint().is_none());
    let mut page = LedgerCandidatePageV1 {
        format: "runtime-ledger-candidates-v1".into(),
        binding: request.binding.clone(),
        active_revision: 13,
        cursor: Some("same".into()),
        next_cursor: Some("same".into()),
        groups: request.groups.clone(),
        complete: false,
    };
    assert!(!page.validate());
    page.next_cursor = Some("next".into());
    assert!(page.validate());
    page.complete = true;
    assert!(!page.validate());
    page.next_cursor = None;
    assert!(page.validate());
}
#[test]
fn binding_decoder_and_refusal_precedence_are_stable() {
    let accepted = binding();
    let original = serde_json::to_vec_pretty(&accepted).unwrap();
    let artifact = LedgerBindingArtifactV1::parse_for(&original, &accepted).unwrap();
    assert_eq!(artifact.original_bytes(), &original);
    assert_eq!(artifact.binding(), &accepted);
    assert_eq!(
        format!("{accepted:?}"),
        r#"LedgerBindingV1 { binding_sha256: "85ce9c95f971e3c9c84a4a926ac2f64b7e84704172e77f12998891d6c5dd2e4d" }"#
    );
    assert_eq!(
        artifact.bytes_sha256(),
        "6845cd231a972014ec4a374948957c7eae4c880129f063a4e6b954159c21a5b5"
    );
    assert_eq!(
        format!("{artifact:?}"),
        r#"LedgerBindingArtifactV1 { bytes: 735, bytes_sha256: "6845cd231a972014ec4a374948957c7eae4c880129f063a4e6b954159c21a5b5" }"#
    );
    assert_eq!(
        serde_json::to_string(&LedgerSourceFormatV1::V1).unwrap(),
        r#""v1""#
    );
    assert_eq!(
        serde_json::to_string(&LedgerSourceFormatV1::V2).unwrap(),
        r#""v2""#
    );
    let mut bad_accepted = accepted.clone();
    bad_accepted.sandbox_revision = 0;
    assert_eq!(
        LedgerBindingArtifactV1::parse_for(&vec![b' '; 8193], &bad_accepted).unwrap_err(),
        LedgerBindingRefusal::Oversized
    );
    assert_eq!(
        LedgerBindingArtifactV1::parse_for(b"{}", &bad_accepted).unwrap_err(),
        LedgerBindingRefusal::InvalidEvidence
    );
    assert_eq!(
        LedgerBindingArtifactV1::parse_for(&original, &bad_accepted).unwrap_err(),
        LedgerBindingRefusal::InvalidEvidence
    );
    let mut changed = accepted.clone();
    changed.sandbox_revision += 1;
    assert_eq!(
        LedgerBindingArtifactV1::parse_for(&original, &changed).unwrap_err(),
        LedgerBindingRefusal::BindingChanged
    );
    let mut value = serde_json::to_value(&accepted).unwrap();
    value["unknown"] = true.into();
    assert!(serde_json::from_value::<LedgerBindingV1>(value).is_err());
    let mut value = serde_json::to_value(&accepted).unwrap();
    value.as_object_mut().unwrap().remove("source_format");
    assert!(serde_json::from_value::<LedgerBindingV1>(value).is_err());
    let text = String::from_utf8(original).unwrap();
    let duplicate = text.replacen("{", "{\"source_format\":\"v2\",", 1);
    assert!(serde_json::from_str::<LedgerBindingV1>(&duplicate).is_err());
    assert!(serde_json::from_str::<LedgerSourceFormatV1>("\"V2\"").is_err());
    assert_eq!(
        serde_json::from_str::<LedgerSourceFormatV1>("\"v2\"").unwrap(),
        LedgerSourceFormatV1::V2
    );
}

#[test]
fn retirement_digest_list_checks_every_entry() {
    use cma_runtime_wire::runtime_ledger_retirement::ordered;
    let first = "a".repeat(64);
    let second = "b".repeat(64);
    let bad = "C".repeat(64);
    assert!(ordered(&[]));
    assert!(ordered(&[first.clone()]));
    assert!(ordered(&[first.clone(), second.clone()]));
    assert!(!ordered(&[first.clone(), second.clone(), bad.clone()]));
    assert!(!ordered(&[bad, first.clone(), second.clone()]));
    assert!(!ordered(&[first.clone(), second.clone(), second.clone()]));
    assert!(!ordered(&[first.clone(), second, first]));
}

#[test]
fn collection_page_and_evidence_refuse_changed_fields() {
    use cma_runtime_wire::runtime_ledger_collection::{
        CollectionObservation, LedgerGroupAuthorityV1, LedgerGroupDecisionV1,
        LedgerGroupEvidenceV1, LedgerResourceRevisionV1,
    };
    use sha2::{Digest, Sha256};
    let binding = binding();
    let group = CollectionGroup::Agent {
        agent_id: "ag".into(),
    };
    let page = LedgerCandidatePageV1 {
        format: "runtime-ledger-candidates-v1".into(),
        binding: binding.clone(),
        active_revision: 13,
        cursor: None,
        next_cursor: None,
        groups: vec![group.clone()],
        complete: true,
    };
    let page_bytes = serde_json::to_vec_pretty(&page).unwrap();
    let request = CollectionRequest {
        format: "runtime-ledger-authority-request-v1".into(),
        operation_id: "00000000-0000-0000-0000-000000000002".into(),
        binding: binding.clone(),
        active_revision: 13,
        page_sha256: format!("{:x}", Sha256::digest(&page_bytes)),
        groups: vec![group.clone()],
    };
    assert!(request.matches_page(&page_bytes, &binding));
    let mut changed = request.clone();
    changed.active_revision = 14;
    assert!(!changed.matches_page(&page_bytes, &binding));
    changed.active_revision = 13;
    changed.groups[0] = CollectionGroup::Agent {
        agent_id: "another".into(),
    };
    assert!(!changed.matches_page(&page_bytes, &binding));
    let mut padded_request = serde_json::to_vec(&request).unwrap();
    padded_request.resize(65536, b' ');
    assert!(CollectionRequest::decode(&padded_request).is_some());
    padded_request.push(b' ');
    assert!(CollectionRequest::decode(&padded_request).is_none());
    let mut page_padded = page_bytes;
    page_padded.resize(2 * 1024 * 1024, b' ');
    assert!(LedgerCandidatePageV1::decode_for(&page_padded, &binding).is_some());
    page_padded.push(b' ');
    assert!(LedgerCandidatePageV1::decode_for(&page_padded, &binding).is_none());
    let request_hash = request.fingerprint().unwrap();
    let evidence = LedgerGroupEvidenceV1 {
        format: "runtime-ledger-group-evidence-v1".into(),
        request_sha256: request_hash.clone(),
        binding_sha256: binding.binding_sha256().unwrap(),
        group_key: group.key(),
        sandbox_revision: 7,
        resource_revisions: vec![
            LedgerResourceRevisionV1 {
                resource_sha256: "1".repeat(64),
                revision: 1,
            },
            LedgerResourceRevisionV1 {
                resource_sha256: "2".repeat(64),
                revision: 2,
            },
        ],
        source_sha256: "3".repeat(64),
        observed_at: "2026-11-11T00:00:00Z".into(),
        decision: LedgerGroupDecisionV1::SettledDeleted,
    };
    let batch = |evidence: LedgerGroupEvidenceV1| {
        let bytes = serde_json::to_vec(&evidence).unwrap();
        let hash = format!("{:x}", Sha256::digest(&bytes));
        CollectionObservation {
            format: "runtime-ledger-authority-batch-v1".into(),
            request_sha256: request_hash.clone(),
            groups: vec![LedgerGroupAuthorityV1 {
                format: "runtime-ledger-group-authority-v1".into(),
                binding: binding.clone(),
                group_key: evidence.group_key,
                sandbox_revision: evidence.sandbox_revision,
                resource_revisions: evidence.resource_revisions,
                observed_at: evidence.observed_at,
                observation_sha256: hash.clone(),
                decision: evidence.decision,
                evidence_reference: format!("sha256:{hash}"),
            }],
            evidence: vec![bytes],
            dependencies_read: 256,
            source_bytes: 16777216,
        }
    };
    let valid = batch(evidence.clone());
    assert!(valid.validate_for(&request));
    let mut oversized = valid.clone();
    oversized.evidence[0].resize(1_500_000, b' ');
    let oversized_hash = format!("{:x}", Sha256::digest(&oversized.evidence[0]));
    oversized.groups[0].observation_sha256 = oversized_hash.clone();
    oversized.groups[0].evidence_reference = format!("sha256:{oversized_hash}");
    assert!(!oversized.validate_for(&request));
    let mut changed = valid.clone();
    changed.groups[0].resource_revisions[0].revision = 2;
    assert!(!changed.validate_for(&request));
    changed = valid.clone();
    changed.groups[0].evidence_reference.replace_range(..1, "S");
    assert!(!changed.validate_for(&request));
    changed = valid.clone();
    changed.dependencies_read = 257;
    assert!(!changed.validate_for(&request));
    let mut request_many = request.clone();
    request_many.groups.push(CollectionGroup::Agent {
        agent_id: "ag-next".into(),
    });
    request_many.groups.sort_by_key(CollectionGroup::key);
    let mut all_groups = valid.clone();
    all_groups.request_sha256 = request_many.fingerprint().unwrap();
    all_groups.groups.clear();
    all_groups.evidence.clear();
    for group in &request_many.groups {
        let mut row = evidence.clone();
        row.request_sha256 = all_groups.request_sha256.clone();
        row.group_key = group.key();
        let mut one = batch(row);
        all_groups.groups.append(&mut one.groups);
        all_groups.evidence.append(&mut one.evidence);
    }
    assert!(all_groups.validate_for(&request_many));
    for position in [0, 1] {
        let mut rejected = all_groups.clone();
        rejected.evidence[position].clear();
        assert!(!rejected.validate_for(&request_many));
    }
    let mut reversed = evidence;
    reversed.resource_revisions.reverse();
    assert!(!batch(reversed).validate_for(&request));
    let mut padded_observation = serde_json::to_vec(&valid).unwrap();
    padded_observation.resize(4 * 1024 * 1024, b' ');
    assert!(CollectionObservation::decode_for(&padded_observation, &request).is_some());
    padded_observation.push(b' ');
    assert!(CollectionObservation::decode_for(&padded_observation, &request).is_none());
}

#[test]
fn collection_decoders_keep_tag_and_field_refusals() {
    let agent =
        serde_json::from_str::<CollectionGroup>(r#"{"kind":"agent","agent_id":"a"}"#).unwrap();
    let worktree = serde_json::from_str::<CollectionGroup>(
        r#"{"kind":"worktree","workspace":"w","name":"n"}"#,
    )
    .unwrap();
    assert_eq!(
        agent,
        CollectionGroup::Agent {
            agent_id: "a".into()
        }
    );
    assert_eq!(
        worktree,
        CollectionGroup::Worktree {
            workspace: "w".into(),
            name: "n".into()
        }
    );
    assert_eq!(
        serde_json::to_string(&worktree).unwrap(),
        r#"{"kind":"worktree","workspace":"w","name":"n"}"#
    );
    for (text, expected) in [
        (r#"{"kind":"agent"}"#, "missing field `agent_id`"),
        (
            r#"{"kind":"agent","agent_id":"a","extra":true}"#,
            "unknown field `extra`",
        ),
        (
            r#"{"kind":"agent","agent_id":"a","agent_id":"b"}"#,
            "duplicate field `agent_id`",
        ),
        (
            r#"{"kind":"agent","agent_id":42}"#,
            "invalid type: integer `42`, expected a string",
        ),
        (r#"{"kind":"future"}"#, "unknown variant `future`"),
    ] {
        let error = serde_json::from_str::<CollectionGroup>(text)
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{error}");
    }
    let binding = binding();
    let request = CollectionRequest {
        format: "runtime-ledger-authority-request-v1".into(),
        operation_id: "00000000-0000-0000-0000-000000000002".into(),
        binding,
        active_revision: 13,
        page_sha256: "1".repeat(64),
        groups: vec![agent],
    };
    let canonical = serde_json::to_string(&request).unwrap();
    assert!(CollectionRequest::decode(canonical.as_bytes()).is_some());
    let duplicate = canonical.replacen('{', "{\"active_revision\":13,", 1);
    let error = serde_json::from_str::<CollectionRequest>(&duplicate)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("duplicate field `active_revision`"),
        "{error}"
    );
    let unknown = canonical.replacen('{', "{\"extra\":true,", 1);
    let error = serde_json::from_str::<CollectionRequest>(&unknown)
        .unwrap_err()
        .to_string();
    assert!(error.contains("unknown field `extra`"), "{error}");
    let mut missing = serde_json::to_value(request).unwrap();
    missing.as_object_mut().unwrap().remove("active_revision");
    let error = serde_json::from_value::<CollectionRequest>(missing)
        .unwrap_err()
        .to_string();
    assert!(error.contains("missing field `active_revision`"), "{error}");
}
