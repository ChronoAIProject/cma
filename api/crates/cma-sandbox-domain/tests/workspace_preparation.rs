//! How the preparation of a Workspace is asked for, and how a failed one is repeated.
use cma_runtime_wire::workspace::{WorkspaceRequest, WorkspaceSource as RuntimeSource};
use cma_sandbox_contract::workspace_prepare_observation::{Code, Observation, Stage};
use cma_sandbox_domain::execution::ProvisioningExecution;
use cma_sandbox_domain::profiles::WorkspaceLocation;
use cma_sandbox_domain::status::WorkspaceStatus;
use cma_sandbox_domain::store::SandboxStoreError;
use cma_sandbox_domain::typed_failure::TypedFailure;
use cma_sandbox_domain::workspace::preparation::{
    asked_source, attempt_settlement, found_commit_is_proved, observed_parts, recovery_is_kept,
    request_parts, runtime_source, AttemptEvidence, AttemptSettlement, KeptRecovery, RequestParts,
    SourceView,
};
use cma_sandbox_domain::workspace::{Workspace, WorkspaceSource};
use cma_sandbox_domain::workspace_prepare_observations::WorkspacePrepareObservation;
use cma_types::content_digest;
use serde_json::{json, Value};

const CONFLICT: SandboxStoreError = SandboxStoreError::WorkspaceRecoveryConflict;

fn sources() -> [WorkspaceSource; 7] {
    let snapshot =
        |reference: Option<&str>, found: Option<&str>| WorkspaceSource::RepositorySnapshot {
            url: "address".into(),
            reference: reference.map(Into::into),
            source_commit: found.map(Into::into),
        };
    let public = |found: Option<&str>| WorkspaceSource::PublicRepositorySnapshot {
        url: "address".into(),
        commit: "asked".into(),
        source_commit: found.map(Into::into),
    };
    [
        snapshot(Some("main"), Some("found")),
        snapshot(None, None),
        public(Some("found")),
        public(None),
        WorkspaceSource::GitRepository {
            url: "address".into(),
            reference: Some("main".into()),
        },
        WorkspaceSource::GitRepository {
            url: "address".into(),
            reference: None,
        },
        WorkspaceSource::Empty,
    ]
}

fn workspace(source: &WorkspaceSource) -> Workspace {
    serde_json::from_value(json!({
        "id": "space", "sandbox_id": "sandbox", "owner": "owner", "origin": {"type": "manual"},
        "profile": {
            "id": "profile", "revision": 1, "digest": "b".repeat(64),
            "content": {
                "location": {"type": "repository_snapshot", "url": "address", "connection_id": "connection"},
                "name": "project", "setup_commands": [], "agent_profiles": []
            }
        },
        "name": "project", "path": "/home/cma/project", "source": source, "status": "preparing",
        "work": {
            "ready_at": "created", "next_fence": 1, "attempts": 0,
            "execution": ProvisioningExecution::default()
        },
        "next_worktree_number": 1, "created_at": "created", "revision": 1
    }))
    .unwrap()
}

/// The Workspace with a kept recovery and these attempts: operation, initialized commit, final commit.
fn repeated(
    source: &WorkspaceSource,
    attempts: &[(&str, Option<&str>, Option<Option<&str>>)],
) -> Workspace {
    let space = workspace(source);
    let attempts: Vec<Value> = attempts
        .iter()
        .map(|(operation, initialized, completed)| {
            let mut attempt = json!({
                "operation_id": operation, "requested_by": "owner", "admitted_at": "created",
                "original_failure": {"class": "class", "detail": "detail"}
            });
            if let Some(initialized) = initialized {
                attempt["initialized_source_commit"] = json!(initialized);
            }
            if let Some(completed) = completed {
                attempt["completion"] = json!({
                    "prepared": {
                        "operation_id": operation, "request_sha256": "", "workspace_id": "space",
                        "name": "project", "path": "/home/cma/project", "resolved_commit": "commit"
                    },
                    "preserved_path": "path", "original_journal_sha256": "journal"
                });
                if let Some(completed) = completed {
                    attempt["completion"]["prepared"]["source_commit"] = json!(completed);
                }
            }
            attempt
        })
        .collect();
    let mut stored = json!(space);
    stored["work"]["prepare_recovery"] = json!({
        "binding_sha256": space.prepare_recovery_binding().unwrap(),
        "original": space.original_prepare_request().unwrap(), "attempts": attempts
    });
    serde_json::from_value(stored).unwrap()
}

#[test]
fn each_source_gives_its_own_parts() {
    for source in sources() {
        let told = match source.view() {
            SourceView::Snapshot {
                url,
                reference,
                found,
            } => {
                json!({"type": "repository_snapshot", "url": url, "reference": reference, "source_commit": found})
            }
            SourceView::PublicSnapshot { url, commit, found } => {
                json!({"type": "public_repository_snapshot", "url": url, "commit": commit, "source_commit": found})
            }
            SourceView::Repository { url, reference } => {
                json!({"type": "git_repository", "url": url, "reference": reference})
            }
            SourceView::Empty => json!({"type": "empty"}),
        };
        assert_eq!(WorkspaceSource::from_view(source.view()), source);
        assert!(match (source.view(), asked_source(source.view())) {
            (
                SourceView::Snapshot { reference, .. },
                SourceView::Snapshot {
                    reference: kept,
                    found,
                    ..
                },
            ) => reference == kept && found.is_none(),
            (
                SourceView::PublicSnapshot { commit, .. },
                SourceView::PublicSnapshot {
                    commit: kept,
                    found,
                    ..
                },
            ) => commit == kept && found.is_none(),
            (
                SourceView::Repository { reference, .. },
                SourceView::Repository {
                    reference: kept, ..
                },
            ) => reference == kept,
            (SourceView::Empty, SourceView::Empty) => true,
            _ => false,
        });
        // A new variant must be added here.
        match &source {
            WorkspaceSource::RepositorySnapshot { .. }
            | WorkspaceSource::PublicRepositorySnapshot { .. }
            | WorkspaceSource::GitRepository { .. }
            | WorkspaceSource::Empty => {}
        }
        assert_eq!(
            serde_json::from_value::<WorkspaceSource>(told).unwrap(),
            source
        );
    }
}

#[test]
fn the_runtime_gets_the_stored_source() {
    let reference = Some("main".to_owned());
    let url = || "address".to_owned();
    let snapshot = |reference| RuntimeSource::RepositorySnapshot {
        url: url(),
        reference,
    };
    let public = || RuntimeSource::PublicRepositorySnapshot {
        url: url(),
        commit: "asked".into(),
    };
    let clone = |reference| RuntimeSource::Clone {
        url: url(),
        reference,
    };
    let expected = [
        snapshot(reference.clone()),
        snapshot(None),
        public(),
        public(),
        clone(reference),
        clone(None),
        RuntimeSource::Init,
    ];
    for (source, expected) in sources().iter().zip(expected) {
        assert_eq!(runtime_source(source.view()), expected);
    }
}

#[test]
fn a_request_needs_the_execution_limits() {
    let limits = ProvisioningExecution {
        clone_depth: 9,
        ..ProvisioningExecution::default()
    };
    let private = |connection: Option<&str>| WorkspaceLocation::RepositorySnapshot {
        url: "address".into(),
        reference: None,
        connection_id: connection.map(Into::into),
    };
    let named = WorkspaceLocation::Directory {
        name: "project".into(),
    };
    for source in sources() {
        for (location, connection) in [
            (private(Some("connection")), Some("connection")),
            (private(None), None),
            (named.clone(), None),
        ] {
            let parts = RequestParts {
                source: runtime_source(source.view()),
                clone_depth: 9,
                connection: connection.map(Into::into),
            };
            assert_eq!(
                request_parts(Some(limits), source.view(), &location),
                Some(parts)
            );
            assert_eq!(request_parts(None, source.view(), &location), None);
        }
        let mut space = workspace(&source);
        space.work.execution = Some(limits);
        let request = space.original_prepare_request().unwrap();
        let expected = WorkspaceRequest::with_clone_depth(
            "workspace:space:prepare:v1",
            "space",
            "project",
            runtime_source(source.view()),
            9,
        )
        .with_repository_connection(Some("connection".into()));
        assert_eq!(request, expected);
        space.work.execution = None;
        assert_eq!(space.original_prepare_request(), Err(CONFLICT));
    }
}

#[test]
fn only_a_first_preparation_keeps_a_sample() {
    let sample = || {
        let observation = Observation {
            stage: Stage::PrepareRpc,
            code: Code::Transport,
            wire_retryable: None,
        };
        WorkspacePrepareObservation::new(observation, 0, None)
    };
    let first = workspace(&WorkspaceSource::Empty);
    let recorded = |space: &Workspace| {
        let mut space = space.clone();
        space.record_prepare_observation(sample(), true);
        space.work.prepare_observations
    };
    let kept = recorded(&first).unwrap();
    let request = first.original_prepare_request().unwrap();
    assert_eq!(kept.operation_id, request.operation_id);
    assert_eq!(kept.request_sha256, request.request_sha256);
    assert_eq!((kept.first, kept.terminal), (sample(), Some(sample())));
    let mut others = [first.clone(), first.clone(), first.clone(), first];
    others[0].status = WorkspaceStatus::Ready;
    others[1].resolved_commit = Some("commit".into());
    others[2].work.execution = None;
    others[3] = repeated(&WorkspaceSource::Empty, &[("operation", None, None)]);
    for other in others {
        assert_eq!(recorded(&other), None);
        assert!(observed_parts(
            other.status,
            other.resolved_commit.as_deref(),
            other.work.prepare_recovery.as_deref(),
            other.work.execution,
            other.source.view(),
            &other.profile.content.location,
        )
        .is_none());
    }
}

#[test]
fn the_newest_attempt_proves_the_found_commit() {
    let commits = [None, Some("found"), Some("other")];
    for source in sources() {
        let slot = match source.view() {
            SourceView::Snapshot { found, .. } | SourceView::PublicSnapshot { found, .. } => {
                Some(found)
            }
            _ => None,
        };
        assert!(found_commit_is_proved(source.view(), None));
        assert_eq!(
            found_commit_is_proved(source.view(), Some(None)),
            slot.is_none_or(|found| found.is_none())
        );
        for initialized in commits {
            for completed in [None, Some(None), Some(Some("found")), Some(Some("other"))] {
                let newest = AttemptEvidence {
                    completed,
                    initialized,
                };
                let proved = match (slot, completed) {
                    (None, _) => true,
                    (Some(found), Some(completed)) => found.is_some() && found == completed,
                    (Some(found), None) => found == initialized,
                };
                assert_eq!(
                    found_commit_is_proved(source.view(), Some(Some(newest))),
                    proved
                );
                let older = ("older", Some("older"), Some(Some("older")));
                let space = repeated(&source, &[older, ("newest", initialized, completed)]);
                let expected = if proved { Ok(()) } else { Err(CONFLICT) };
                assert_eq!(space.validate_prepare_recovery_binding(), expected);
            }
        }
    }
}

#[test]
fn a_kept_recovery_belongs_to_its_workspace() {
    let source = WorkspaceSource::Empty;
    assert_eq!(
        workspace(&source).validate_prepare_recovery_binding(),
        Ok(())
    );
    assert!(recovery_is_kept(None));
    for (attempts, kept) in [(0, false), (1, true), (64, true), (65, false)] {
        let space = repeated(&source, &vec![("operation", None, None); attempts]);
        let expected = if kept { Ok(()) } else { Err(CONFLICT) };
        assert_eq!(space.validate_prepare_recovery_binding(), expected);
    }
    let good = repeated(&source, &[("operation", None, None)]);
    let changes: [fn(&mut Workspace); 4] = [
        |space| space.path = "/home/cma/other".into(),
        |space| space.work.execution = None,
        |space| {
            space
                .work
                .prepare_recovery
                .as_mut()
                .unwrap()
                .binding_sha256
                .push('0')
        },
        |space| {
            space
                .work
                .prepare_recovery
                .as_mut()
                .unwrap()
                .original
                .name
                .push('0')
        },
    ];
    for change in changes {
        let mut changed = good.clone();
        change(&mut changed);
        assert_eq!(changed.validate_prepare_recovery_binding(), Err(CONFLICT));
    }
    let request = |source: RuntimeSource| {
        WorkspaceRequest::new("operation", "space", "project", source)
            .with_repository_connection(Some("connection".into()))
    };
    let mut requests: Vec<_> = sources()
        .iter()
        .map(|source| request(runtime_source(source.view())))
        .collect();
    requests.dedup();
    let changes: [fn(&mut WorkspaceRequest); 7] = [
        |request| request.operation_id.push('0'),
        |request| request.request_sha256.push('0'),
        |request| request.workspace_id.push('0'),
        |request| request.name.push('0'),
        |request| request.clone_depth += 1,
        |request| request.repository_connection_id = None,
        |request| request.repository_connection_id = Some("other".into()),
    ];
    for change in changes {
        let mut changed = request(RuntimeSource::Init);
        change(&mut changed);
        requests.push(changed);
    }
    for left in &requests {
        for right in &requests {
            let kept = KeptRecovery {
                kept_binding: "digest",
                binding: "digest",
                kept_request: left,
                request: right,
                attempts: 1,
            };
            assert_eq!(recovery_is_kept(Some(kept)), left == right);
            let foreign = KeptRecovery {
                binding: "other",
                ..kept
            };
            assert!(!recovery_is_kept(Some(foreign)));
        }
    }
}

#[test]
fn only_the_newest_attempt_is_settled() {
    let failure = TypedFailure {
        class: "class".into(),
        detail: "now".into(),
    };
    for source in sources() {
        let found = match source.view() {
            SourceView::Snapshot { found, .. } | SourceView::PublicSnapshot { found, .. } => {
                Some(found)
            }
            _ => None,
        };
        for failed in [None, Some(&failure)] {
            let settled = match (failed, found) {
                (None, Some(found)) => AttemptSettlement::Initialized(found),
                _ => AttemptSettlement::Outcome,
            };
            let ask = |newest, operation| {
                attempt_settlement(newest, operation, failed.is_some(), source.view())
            };
            assert_eq!(ask(Some("newest"), "newest"), settled);
            assert_eq!(ask(Some("newest"), "older"), AttemptSettlement::Other);
            assert_eq!(ask(None, "newest"), AttemptSettlement::Other);
            let mut before = repeated(
                &source,
                &[("older", None, None), ("newest", Some("earlier"), None)],
            );
            before.work.prepare_recovery.as_mut().unwrap().attempts[1].failed =
                Some(TypedFailure {
                    class: "class".into(),
                    detail: "earlier".into(),
                });
            for operation in ["newest", "older", "unknown"] {
                let mut after = before.clone();
                after.settle_prepare_recovery(operation, failed);
                let mut expected = before.clone();
                if operation == "newest" {
                    let attempt = &mut expected.work.prepare_recovery.as_mut().unwrap().attempts[1];
                    attempt.failed = failed.cloned();
                    if let AttemptSettlement::Initialized(found) = settled {
                        attempt.initialized_source_commit = found.map(Into::into);
                    }
                }
                assert_eq!(after, expected);
            }
        }
    }
}

#[test]
fn the_digest_covers_the_exact_fields() {
    let limits = ProvisioningExecution::default();
    let asked = [
        json!({"type": "repository_snapshot", "url": "address", "reference": "main"}),
        json!({"type": "repository_snapshot", "url": "address"}),
        json!({"type": "public_repository_snapshot", "url": "address", "commit": "asked"}),
        json!({"type": "public_repository_snapshot", "url": "address", "commit": "asked"}),
        json!({"type": "git_repository", "url": "address", "reference": "main"}),
        json!({"type": "git_repository", "url": "address"}),
        json!({"type": "empty"}),
    ];
    for (source, asked) in sources().iter().zip(asked) {
        let space = workspace(source);
        let expected = content_digest(&json!({
            "id": "space", "sandbox_id": "sandbox", "owner": "owner", "origin": {"type": "manual"},
            "profile": space.profile, "name": "project", "path": "/home/cma/project",
            "source": asked, "created_at": "created", "execution": limits
        }));
        assert_eq!(space.prepare_recovery_binding(), Ok(expected.unwrap()));
    }
}

#[test]
fn the_digest_binds_every_field_but_the_found_commit() {
    let digest = |space: &Workspace| space.prepare_recovery_binding().unwrap();
    let base = workspace(&sources()[0]);
    let mut seen = vec![digest(&base)];
    let same: [fn(&mut Workspace); 6] = [
        |space| {
            space.source = WorkspaceSource::RepositorySnapshot {
                url: "address".into(),
                reference: Some("main".into()),
                source_commit: None,
            }
        },
        |space| space.status = WorkspaceStatus::Failed,
        |space| space.revision += 1,
        |space| space.work.attempts += 1,
        |space| space.resolved_commit = Some("commit".into()),
        |space| space.next_worktree_number += 1,
    ];
    for change in same {
        let mut changed = base.clone();
        change(&mut changed);
        assert_eq!(digest(&changed), seen[0]);
    }
    let changes: [fn(&mut Workspace); 13] = [
        |space| space.id = serde_json::from_value(json!("other")).unwrap(),
        |space| space.sandbox_id = serde_json::from_value(json!("other")).unwrap(),
        |space| space.owner = serde_json::from_value(json!("other")).unwrap(),
        |space| {
            space.origin =
                serde_json::from_value(json!({"type": "sandbox_profile", "index": 0})).unwrap()
        },
        |space| space.profile.revision += 1,
        |space| space.name.push('0'),
        |space| space.path.push('0'),
        |space| space.source = sources()[1].clone(),
        |space| space.source = sources()[2].clone(),
        |space| space.source = sources()[4].clone(),
        |space| space.source = WorkspaceSource::Empty,
        |space| space.created_at.push('0'),
        |space| space.work.execution = None,
    ];
    for change in changes {
        let mut changed = base.clone();
        change(&mut changed);
        seen.push(digest(&changed));
    }
    let count = seen.len();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), count);
}
