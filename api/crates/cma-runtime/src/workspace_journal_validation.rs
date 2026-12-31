use cma_runtime::admission::{workspace_operation, JournalOperation};
use cma_runtime::admission::{
    receipt_binding, setup_receipts, workspace_receipt, ReceiptEvidence, SetupCommand,
};
use cma_runtime::retained_trash_source::{
    historical_removal_matches, indexed_slot_purge_matches, indexed_trash_source,
    indexed_workspace_discard_matches, indexed_workspace_removal_matches,
    retained_source_digest_matches, retained_workspace_marker, retained_workspace_path_candidate,
    retained_workspace_publication, HistoricalRemoval, IndexedTrashSource, WorkspacePublication,
};
use cma_runtime::workspace_receipt_path::{
    workspace_receipt_path, workspace_receipt_source, WorkspaceReceiptSource,
};
use cma_runtime::workspace_journal_rules::{
    workspace_prepare_depth_allowed, workspace_request_identity_matches, workspace_request_name_allowed,
    workspace_optional_receipt_allowed, workspace_prepare_check,
    WorkspacePrepareCheck, WorkspacePrepareSource, WorkspaceRequestIdentity,
};
use sha2::{Digest, Sha256};
use std::path::Path;

use super::{corrupt, Record};
use crate::config::RuntimeConfig;
use crate::failure::Result;

// formal: core — Decode only the selected Workspace request and validate its bound receipt after admission. | admission::workspace_operation
pub(super) fn validate_request_and_receipt(
    record: &Record,
    home: &Path,
    allow_local_git: bool,
) -> Result<()> {
    let valid = match workspace_operation(record.kind.as_bytes()) {
        Some(JournalOperation::WorkspacePrepare) => serde_json::from_value::<
            cma_runtime_wire::workspace::WorkspaceRequest,
        >(record.request.clone())
        .is_ok_and(|request| {
            valid_prepare_request(&request, record, allow_local_git)
                && receipt_is_absent_or(record, |value| {
                    serde_json::from_value::<cma_runtime_wire::workspace::WorkspaceReceipt>(
                        value.clone(),
                    )
                    .is_ok_and(|receipt| valid_workspace_receipt(&request, &receipt, home))
                })
        }),
        Some(JournalOperation::WorkspaceSetup) => serde_json::from_value::<
            cma_runtime_wire::workspace::WorkspaceSetupRequest,
        >(record.request.clone())
        .is_ok_and(|request| {
            valid_setup_request(&request, record)
                && receipt_is_absent_or(record, |value| {
                    serde_json::from_value::<cma_runtime_wire::workspace::SetupReceipt>(
                        value.clone(),
                    )
                    .is_ok_and(|receipt| valid_setup_receipt(&request, &receipt))
                })
        }),
        Some(JournalOperation::WorkspaceRemove) => serde_json::from_value::<
            cma_runtime_wire::workspace::WorkspaceRemoveRequest,
        >(record.request.clone())
        .is_ok_and(|request| {
            valid_remove_request(&request, record)
                && receipt_is_absent_or(record, |value| {
                    serde_json::from_value::<cma_runtime_wire::workspace::WorkspaceRemoveReceipt>(
                        value.clone(),
                    )
                    .is_ok_and(|receipt| valid_remove_receipt(&request, &receipt))
                })
        }),
        _ => false,
    };
    valid
        .then_some(())
        .ok_or_else(|| corrupt("workspace journal request or receipt is invalid"))
}

// formal: core — Check decoded prepare identity, name and depth before executing its checked source validation plan. | workspace_journal_rules::workspace_prepare_check
fn valid_prepare_request(
    request: &cma_runtime_wire::workspace::WorkspaceRequest,
    record: &Record,
    allow_local_git: bool,
) -> bool {
    use cma_runtime_wire::workspace::WorkspaceSource;
    if !request_identity_matches(
        request.workspace_id.as_str(),
        &request.operation_id,
        &request.request_sha256,
        &request.computed_sha256(),
        record,
    ) || !workspace_request_name_allowed(request.name.as_bytes())
        || !workspace_prepare_depth_allowed(request.clone_depth)
    {
        return false;
    }
    let source = match &request.source {
        WorkspaceSource::Clone { url, reference } => WorkspacePrepareSource::Clone {
            url,
            reference: reference.as_deref(),
        },
        WorkspaceSource::RepositorySnapshot { url, reference } => WorkspacePrepareSource::Snapshot {
            url,
            reference: reference.as_deref(),
        },
        WorkspaceSource::PublicRepositorySnapshot { url, commit } => {
            WorkspacePrepareSource::Archive { url, commit }
        }
        WorkspaceSource::Init => WorkspacePrepareSource::Init,
    };
    match workspace_prepare_check(source, allow_local_git) {
        WorkspacePrepareCheck::Ready => true,
        WorkspacePrepareCheck::Git { url, reference, allow_local } => {
            crate::workspace_source::validate_clone_url(url, allow_local).is_ok()
                && reference.is_none_or(cma_runtime::journal_operation::journal_worktree_selector)
        }
        WorkspacePrepareCheck::Archive { url, commit } => {
            cma_runtime_wire::workspace::public_repository_archive_url(url, commit).is_some()
        }
    }
}

// formal: core — Validate the decoded setup binding, name, bounds and command order. | workspace_journal_rules::workspace_request_identity_matches
fn valid_setup_request(
    request: &cma_runtime_wire::workspace::WorkspaceSetupRequest,
    record: &Record,
) -> bool {
    request_identity_matches(
        request.workspace_id.as_str(),
        &request.operation_id,
        &request.request_sha256,
        &request.computed_sha256(),
        record,
    ) && workspace_request_name_allowed(request.name.as_bytes())
        && crate::command::CommandLimits::install(
            request.timeout_seconds,
            request.total_timeout_seconds,
            request.output_limit_bytes,
        )
        .is_ok()
        && crate::command::validate_commands(&request.commands).is_ok()
}

// formal: core — Check the exact decoded removal request binding and Workspace name. | workspace_journal_rules::workspace_request_identity_matches
fn valid_remove_request(
    request: &cma_runtime_wire::workspace::WorkspaceRemoveRequest,
    record: &Record,
) -> bool {
    request_identity_matches(
        request.workspace_id.as_str(),
        &request.operation_id,
        &request.request_sha256,
        &request.computed_sha256(),
        record,
    ) && workspace_request_name_allowed(request.name.as_bytes())
}

// formal: core — Borrow all retained and decoded identity fields including the computed payload digest. | workspace_journal_rules::workspace_request_identity_matches
fn request_identity_matches(
    workspace_id: &str,
    operation_id: &str,
    request_sha256: &str,
    computed: &str,
    record: &Record,
) -> bool {
    workspace_request_identity_matches(
        WorkspaceRequestIdentity {
            workspace: workspace_id.as_bytes(),
            operation: operation_id.as_bytes(),
            digest: request_sha256.as_bytes(),
        },
        WorkspaceRequestIdentity {
            workspace: record.workspace_id.as_bytes(),
            operation: record.operation_id.as_bytes(),
            digest: record.request_sha256.as_bytes(),
        },
        computed.as_bytes(),
    )
}

// formal: core — Apply the receipt checker to observed evidence and preserve the optional receipt policy. | workspace_journal_rules::workspace_optional_receipt_allowed
fn receipt_is_absent_or(
    record: &Record,
    validate: impl FnOnce(&serde_json::Value) -> bool,
) -> bool {
    workspace_optional_receipt_allowed(record.receipt.as_ref().map(validate))
}

// formal: core — Decode native components and pass the exact source and receipt fields to the checked Workspace binding. | admission::workspace_receipt
fn valid_workspace_receipt(
    request: &cma_runtime_wire::workspace::WorkspaceRequest,
    receipt: &cma_runtime_wire::workspace::WorkspaceReceipt,
    home: &Path,
) -> bool {
    use cma_runtime_wire::workspace::WorkspaceSource;
    let source = match &request.source {
        WorkspaceSource::Init => WorkspaceReceiptSource::Init,
        WorkspaceSource::Clone { .. } => WorkspaceReceiptSource::Clone,
        WorkspaceSource::RepositorySnapshot { .. } => WorkspaceReceiptSource::RepositorySnapshot,
        WorkspaceSource::PublicRepositorySnapshot { commit, .. } => {
            WorkspaceReceiptSource::PublicRepositorySnapshot(commit.as_bytes())
        }
    };
    // The caller has already validated the name as one normal component.
    let home: Vec<_> = home.iter().map(|part| part.as_encoded_bytes()).collect();
    let path: Vec<_> = Path::new(&receipt.path)
        .iter()
        .map(|part| part.as_encoded_bytes())
        .collect();
    workspace_receipt(
        (
            receipt.operation_id.as_bytes(),
            receipt.request_sha256.as_bytes(),
            receipt.workspace_id.as_bytes(),
        ),
        (
            request.operation_id.as_bytes(),
            request.request_sha256.as_bytes(),
            request.workspace_id.as_bytes(),
        ),
        (receipt.name.as_bytes(), request.name.as_bytes()),
        workspace_receipt_path(&home, request.name.as_bytes(), &path),
        receipt.resolved_commit.as_bytes(),
        workspace_receipt_source(source),
        receipt.source_commit.as_deref().map(str::as_bytes),
    )
}

// formal: core — Supply the full decoded command list and bound setup request to the checked receipt rule. | admission::setup_receipts
fn valid_setup_receipt(
    request: &cma_runtime_wire::workspace::WorkspaceSetupRequest,
    receipt: &cma_runtime_wire::workspace::SetupReceipt,
) -> bool {
    let commands: Vec<_> = receipt
        .commands
        .iter()
        .map(|row| SetupCommand {
            index: row.index,
            exit_code: row.exit_code,
            stdout: row.stdout_sha256.as_bytes(),
            stderr: row.stderr_sha256.as_bytes(),
        })
        .collect();
    setup_receipts(
        (
            receipt.operation_id.as_bytes(),
            receipt.request_sha256.as_bytes(),
            receipt.workspace_id.as_bytes(),
        ),
        (
            request.operation_id.as_bytes(),
            request.request_sha256.as_bytes(),
            request.workspace_id.as_bytes(),
        ),
        request.commands.len(),
        &commands,
    )
}

// formal: core — Borrow the decoded removal receipt and request fields for exact binding. | admission::receipt_binding
fn valid_remove_receipt(
    request: &cma_runtime_wire::workspace::WorkspaceRemoveRequest,
    receipt: &cma_runtime_wire::workspace::WorkspaceRemoveReceipt,
) -> bool {
    receipt_binding(
        (
            receipt.operation_id.as_bytes(),
            receipt.request_sha256.as_bytes(),
            receipt.workspace_id.as_bytes(),
        ),
        (
            request.operation_id.as_bytes(),
            request.request_sha256.as_bytes(),
            request.workspace_id.as_bytes(),
        ),
        ReceiptEvidence::TargetOnly,
    )
}

pub(crate) struct IndexedTrashEvidence {
    pub scope: String,
    pub action: String,
    pub outcome: Vec<u8>,
    pub fingerprint: [u8; 32],
    pub workspace_publications: Vec<(String, Vec<u8>)>,
}

type ReadIndexedTrash = dyn Fn(&str) -> Result<Option<IndexedTrashEvidence>> + Send + Sync;

pub(crate) struct LegacyTrash {
    pub config: RuntimeConfig,
    pub read_indexed: Option<Box<ReadIndexedTrash>>,
}

impl LegacyTrash {
    // formal: core — Read the retained and indexed evidence around the checked observed Workspace marker. | retained_trash_source::retained_workspace_marker
    pub(super) fn source_parent(
        &self,
        path: &Path,
        operation: &str,
        digest: &str,
        identity: (u64, u64),
    ) -> Result<Option<std::path::PathBuf>> {
        crate::persistent_home::verify(&self.config)?;
        let observed = crate::workspace_removal_paths::artifact_workspace(path)
            .ok()
            .flatten();
        if retained_workspace_marker(observed.as_deref(), operation) {
            if let Some(source) = historical_trash_source(&self.config, operation, digest)? {
                return Ok(source.parent().map(Path::to_owned));
            }
        }
        let Some(evidence) = self
            .read_indexed
            .as_ref()
            .map(|read| read(operation))
            .transpose()?
            .flatten()
        else {
            return Ok(None);
        };
        legacy_trash_source_parent(
            evidence,
            &self.config.home,
            observed.as_deref(),
            operation,
            digest,
            identity,
        )
    }
}

// formal: core — Read and decode the retained removal only after checking its operation and owner. | retained_trash_source::historical_removal_matches
fn historical_trash_source(
    config: &RuntimeConfig,
    workspace: &str,
    digest: &str,
) -> Result<Option<std::path::PathBuf>> {
    let operation = format!("workspace:{workspace}:remove:v1");
    let Some(record) = super::io::read_canonical(&config.state_root, &operation)? else {
        return Ok(None);
    };
    if !historical_removal_matches(
        HistoricalRemoval {
            operation: record.operation_id.as_bytes(),
            workspace: record.workspace_id.as_bytes(),
            kind: record.kind.as_bytes(),
            status: super::projected_status(record.status),
            sandbox: record.sandbox_id.as_bytes(),
        },
        (
            operation.as_bytes(),
            workspace.as_bytes(),
            config.sandbox_id.as_bytes(),
        ),
    ) {
        return Ok(None);
    }
    super::validate_stored(&record, &config.home, config.allow_local_git)?;
    let request: cma_runtime_wire::workspace::WorkspaceRemoveRequest =
        serde_json::from_value(record.request)
            .map_err(|_| corrupt("historical removal request cannot be decoded"))?;
    Ok([
        Path::new(&request.name).to_owned(),
        Path::new(".cma/preparing").join(workspace),
        Path::new(".cma/removing").join(workspace),
    ]
    .into_iter()
    .find(|source| path_digest_matches(source, digest)))
}

// formal: core — Decode the indexed evidence and apply the checked source and receipt admission. | retained_trash_source::indexed_trash_source
fn legacy_trash_source_parent(
    evidence: IndexedTrashEvidence,
    home: &Path,
    observed: Option<&str>,
    operation: &str,
    source_digest: &str,
    identity: (u64, u64),
) -> Result<Option<std::path::PathBuf>> {
    use cma_runtime_wire::wire::v4::{PurgeAgentSlotReceipt, RemoveWorkspaceReceipt};
    use serde_json::Value;

    let IndexedTrashEvidence {
        scope,
        action,
        outcome,
        fingerprint,
        workspace_publications,
    } = evidence;
    let Ok(scope_value) = serde_json::from_str::<Value>(&scope) else {
        return Ok(None);
    };
    let Ok(outcome) = serde_json::from_slice::<Value>(&outcome) else {
        return Ok(None);
    };
    let workspace = scope_value["workspace"].as_str();
    match indexed_trash_source(
        action.as_bytes(),
        outcome["kind"].as_str(),
        scope_value["kind"].as_str(),
        outcome["code"].as_str(),
    ) {
        IndexedTrashSource::RemovedWorkspace => {
            let Ok(receipt) =
                serde_json::from_value::<RemoveWorkspaceReceipt>(outcome["receipt"].clone())
            else {
                return Ok(None);
            };
            if !indexed_workspace_removal_matches(
                (receipt.rt_op_id.as_bytes(), &receipt.workspace_id),
                operation.as_bytes(),
                workspace,
                observed,
            ) {
                return Ok(None);
            }
            Ok(
                removal_source_matches(
                    workspace_publications,
                    &receipt.workspace_id,
                    source_digest,
                )
                .and_then(|source| source.parent().map(Path::to_owned)),
            )
        }
        IndexedTrashSource::DiscardedInitialization => {
            Ok((indexed_workspace_discard_matches(workspace, observed)
                && crate::workspace_removal_intent::legacy_discard_isolated(
                    home,
                    operation,
                    identity,
                    &fingerprint,
                    source_digest,
                )?)
            .then(|| Path::new(".cma/staging").join(operation).join("checkout")))
        }
        IndexedTrashSource::PurgedAgentSlot => {
            let Ok(receipt) =
                serde_json::from_value::<PurgeAgentSlotReceipt>(outcome["receipt"].clone())
            else {
                return Ok(None);
            };
            let slot = receipt.slot.as_str();
            crate::paths::safe_component(slot, "legacy agent slot")?;
            let source = Path::new(".cma/agents").join(slot).join("home");
            Ok((indexed_slot_purge_matches(
                (receipt.rt_op_id.as_bytes(), slot),
                operation.as_bytes(),
                scope_value["slot"].as_str(),
            ) && path_digest_matches(&source, source_digest))
            .then(|| Path::new(".cma/agents").join(slot)))
        }
        IndexedTrashSource::Unqualified => Ok(None),
    }
}

// formal: core — Decode retained publications and look up the checked source path. | retained_trash_source::retained_workspace_path_candidate
fn removal_source_matches(
    publications: Vec<(String, Vec<u8>)>,
    workspace_id: &str,
    digest: &str,
) -> Option<std::path::PathBuf> {
    use cma_runtime_wire::wire::v4::{BootstrapRuntimeReceipt, InitializeWorkspaceReceipt};

    for (action, bytes) in publications {
        let Ok(outcome) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        let publication =
            retained_workspace_publication(action.as_bytes(), outcome["kind"].as_str());
        let workspace = match publication {
            WorkspacePublication::Bootstrap => {
                serde_json::from_value::<BootstrapRuntimeReceipt>(outcome["receipt"].clone())
                    .map(|value| value.default_workspace)
            }
            WorkspacePublication::Initialize => {
                serde_json::from_value::<InitializeWorkspaceReceipt>(outcome["receipt"].clone())
                    .map(|value| value.workspace)
            }
            WorkspacePublication::Ignore => continue,
        };
        if let Ok(value) = workspace {
            if retained_workspace_path_candidate(
                value.workspace_id.as_bytes(),
                workspace_id.as_bytes(),
                value.name.as_bytes(),
            ) && path_digest_matches(Path::new(&value.name), digest)
            {
                return Some(value.name.into());
            }
        }
    }
    None
}

// formal: core — Render the library digest and compare it with the retained source digest through the checked rule. | retained_trash_source::retained_source_digest_matches
fn path_digest_matches(relative: &Path, digest: &str) -> bool {
    let computed = format!(
        "{:x}",
        Sha256::digest(relative.as_os_str().as_encoded_bytes())
    );
    retained_source_digest_matches(computed.as_bytes(), digest.as_bytes())
}

#[cfg(test)]
mod trash_tests {
    use super::{IndexedTrashEvidence, LegacyTrash, RuntimeConfig};
    use crate::workspace_journal::run_sweeper;
    use crate::workspace_removal_paths::trash_destination;
    use crate::workspace_source::trash::OwnedPath;
    use std::path::Path;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    #[tokio::test]
    async fn trash_worker_retries_busy_indexed_lookup() {
        let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let root = home.join(".trash");
        let source = Path::new(".cma/agents/slot/home");
        let live = home.join(source);
        std::fs::create_dir_all(&live).unwrap();
        std::fs::create_dir(&root).unwrap();
        let operation = "e".repeat(64);
        let target = OwnedPath::capture(&home, &live).unwrap();
        let retired =
            trash_destination(&root, source, target.identity(), &operation, None, true).unwrap();
        std::fs::rename(&live, &retired).unwrap();
        let attempts = Arc::new(AtomicUsize::new(0));
        let read = Arc::clone(&attempts);
        let legacy = LegacyTrash {
            config: RuntimeConfig::for_test(home.clone()),
            read_indexed: Some(Box::new(move |id| {
                assert_eq!(id, operation);
                if read.fetch_add(1, Ordering::Relaxed) == 0 {
                    return Err(crate::failure::RuntimeError::unavailable(
                        "mutation_ledger_busy",
                        "fixture ledger is temporarily busy",
                    ));
                }
                Ok(Some(IndexedTrashEvidence {
                    scope: r#"{"kind":"agent_slot","workspace":"prior","slot":"slot"}"#.into(),
                    action: "purge_agent_slot".into(),
                    outcome: serde_json::to_vec(&serde_json::json!({"kind":"completed",
                        "receipt":{"rt_op_id":id,"slot":"slot"}}))
                    .unwrap(),
                    fingerprint: [0; 32],
                    workspace_publications: Vec::new(),
                }))
            })),
        };
        let (stop, receiver) = tokio::sync::watch::channel(false);
        let worker = tokio::spawn(run_sweeper(home.clone(), Some(Arc::new(legacy)), receiver));
        tokio::time::timeout(std::time::Duration::from_secs(8), async {
            while attempts.load(Ordering::Relaxed) < 2
                || std::fs::read_dir(&root).unwrap().next().is_some()
            {
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap();
        stop.send(true).unwrap();
        worker.await.unwrap();
        assert!(!live.exists());
        std::fs::remove_dir_all(home).unwrap();
    }
}

#[cfg(test)]
mod setup_tests {
    #[test]
    fn workspace_receipt_binds_home_path_and_public_source() {
        use super::valid_workspace_receipt;
        use cma_runtime_wire::workspace::{WorkspaceReceipt, WorkspaceRequest, WorkspaceSource};
        use std::path::Path;

        let request = WorkspaceRequest {
            operation_id: "prepare".into(),
            request_sha256: "1".repeat(64),
            workspace_id: "w".into(),
            name: "project".into(),
            source: WorkspaceSource::PublicRepositorySnapshot {
                url: "https://github.com/example/project".into(),
                commit: "a".repeat(40),
            },
            clone_depth: 1,
            repository_connection_id: None,
        };
        let mut receipt = WorkspaceReceipt {
            operation_id: request.operation_id.clone(),
            request_sha256: request.request_sha256.clone(),
            workspace_id: request.workspace_id.clone(),
            name: request.name.clone(),
            path: "/home//cma/./project/".into(),
            resolved_commit: "b".repeat(40),
            source_commit: Some("a".repeat(40)),
        };
        let home = Path::new("/home/cma");
        assert!(valid_workspace_receipt(&request, &receipt, home));
        assert!(!valid_workspace_receipt(
            &request,
            &receipt,
            Path::new("/home/other")
        ));
        receipt.path = "/home/cma/other".into();
        assert!(!valid_workspace_receipt(&request, &receipt, home));
        receipt.path = "/home/cma/project".into();
        receipt.source_commit = Some(receipt.resolved_commit.clone());
        assert!(!valid_workspace_receipt(&request, &receipt, home));
    }

    use super::valid_setup_receipt;
    use cma_runtime_wire::workspace::{SetupReceipt, WorkspaceSetupRequest};
    use cma_runtime_wire::CommandReceipt;

    #[test]
    fn setup_requires_every_successful_command() {
        let request = WorkspaceSetupRequest::new("op", "id", "project", vec!["true".into()]);
        let mut receipt = SetupReceipt {
            operation_id: request.operation_id.clone(),
            request_sha256: request.request_sha256.clone(),
            workspace_id: request.workspace_id.clone(),
            commands: vec![CommandReceipt {
                index: 0,
                exit_code: 0,
                stdout_sha256: "a".repeat(64),
                stderr_sha256: "b".repeat(64),
            }],
        };
        assert!(valid_setup_receipt(&request, &receipt));
        receipt.commands[0].exit_code = 1;
        assert!(!valid_setup_receipt(&request, &receipt));
        receipt.commands.clear();
        assert!(!valid_setup_receipt(&request, &receipt));
    }
}
