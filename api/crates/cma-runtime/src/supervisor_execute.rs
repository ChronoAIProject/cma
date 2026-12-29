//! Operation execution after the supervisor's authorization and mutation gates.
use cma_runtime_wire::wire::v4::{MutationProvenance, MutationRefusal};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::*;
use crate::mutation_ledger::Fenced;

impl Supervisor {
    pub(super) async fn execute(&self, request: RequestFrame) -> Result<ResponseFrame> {
        self.authorize_preparation(&request).await?;
        let filesystem_identity = match &request {
            RequestFrame::ListAgentFiles(r) => {
                Some((&r.sandbox_id, r.runtime_generation, &r.boot_id))
            }
            RequestFrame::ReadAgentFile(r) => {
                Some((&r.sandbox_id, r.runtime_generation, &r.boot_id))
            }
            RequestFrame::WriteAgentFile(r) => {
                Some((&r.sandbox_id, r.runtime_generation, &r.boot_id))
            }
            RequestFrame::RenameAgentFile(r) => {
                Some((&r.sandbox_id, r.runtime_generation, &r.boot_id))
            }
            RequestFrame::DeleteAgentFile(r) => {
                Some((&r.sandbox_id, r.runtime_generation, &r.boot_id))
            }
            _ => None,
        };
        if let Some((sandbox, generation, boot)) = filesystem_identity {
            if sandbox != &self.config.sandbox_id
                || generation != self.config.generation
                || boot != &self.boot_id
            {
                return Err(RuntimeError::rejected(
                    "filesystem_identity",
                    "filesystem request names a different runtime process",
                ));
            }
        }
        match request {
            RequestFrame::Browser(_) => unreachable!("browser observation dispatches separately"),
            RequestFrame::BrowserControl(_) => {
                unreachable!("browser control dispatches separately")
            }
            RequestFrame::UploadAgentAttachment(upload) => self
                .upload_attachment(upload)
                .await
                .map(ResponseFrame::UploadAgentAttachment),
            RequestFrame::ListAgentFiles(request) => Ok(ResponseFrame::ListAgentFiles(
                crate::agent_filesystem::list(&self.config, request)?,
            )),
            RequestFrame::ReadAgentFile(request) => {
                if let Some(home_identity) = &request.home_identity {
                    let status = self
                        .runtime_status(cma_runtime_wire::runtime_status::RuntimeStatusRequest {
                            sandbox_id: request.sandbox_id.clone(),
                            generation: request.runtime_generation,
                            home_identity: home_identity.clone(),
                        })
                        .await?;
                    // The confined file reader checks full-home mount support
                    // before opening the path.
                    if !status.installation_ready
                        || !status.credential_ready
                        || status.restore_pending
                    {
                        return Err(RuntimeError::rejected(
                            "filesystem_runtime_unready",
                            "runtime is not ready for filesystem access",
                        ));
                    }
                }
                Ok(ResponseFrame::ReadAgentFile(crate::agent_filesystem::read(
                    &self.config,
                    request,
                )?))
            }
            RequestFrame::WriteAgentFile(request) => Ok(ResponseFrame::WriteAgentFile(
                crate::agent_filesystem::write(&self.config, request)?,
            )),
            RequestFrame::RenameAgentFile(request) => Ok(ResponseFrame::RenameAgentFile(
                crate::agent_filesystem::rename_file(&self.config, request)?,
            )),
            RequestFrame::DeleteAgentFile(request) => Ok(ResponseFrame::DeleteAgentFile(
                crate::agent_filesystem::delete(&self.config, request)?,
            )),
            RequestFrame::CacheSkillArchive(archive) => {
                crate::skills::cache_archive(&self.config, &archive)?;
                Ok(ResponseFrame::CacheSkillArchive {
                    sha256: archive.sha256,
                })
            }
            RequestFrame::Resources => Ok(ResponseFrame::Resources(
                self.resources.sample(std::time::Instant::now()).into(),
            )),
            RequestFrame::RuntimeStatus(_)
            | RequestFrame::PreparedAgentStatus(_)
            | RequestFrame::ToolProxyStatus(_) => {
                unreachable!("status requests observe without mutation")
            }
        }
    }
}

tokio::task_local! {
    static MUTATION_REPLAYED: std::sync::atomic::AtomicBool;
}

pub(crate) fn mark_mutation_replayed() {
    let _ = MUTATION_REPLAYED.try_with(|flag| {
        flag.store(true, std::sync::atomic::Ordering::Release);
    });
}

pub(crate) async fn scope_mutation_replay<F: std::future::Future>(future: F) -> (F::Output, bool) {
    MUTATION_REPLAYED
        .scope(std::sync::atomic::AtomicBool::new(false), async move {
            let output = future.await;
            let replayed =
                MUTATION_REPLAYED.with(|flag| flag.load(std::sync::atomic::Ordering::Acquire));
            (output, replayed)
        })
        .await
}

pub(crate) struct MutationObservation {
    action: &'static str,
    operation_digest: String,
    payload_digest: Option<String>,
    boot: String,
    home: Option<String>,
    runtime_generation: u64,
    slot_digest: Option<String>,
    parent_scope_digest: Option<String>,
    fence: u64,
    originating_fence: Option<u64>,
    pub(crate) presented_owner_epoch: Option<u64>,
    pub(crate) confirmed_owner_epoch: Option<u64>,
    pub(crate) replayed: bool,
    started_at: std::time::Instant,
    dispatcher: tracing::Dispatch,
    recorded: bool,
}

impl MutationObservation {
    pub(crate) fn new(
        supervisor: &Supervisor,
        action: &'static str,
        operation: &str,
        fence: u64,
        provenance: Option<&MutationProvenance>,
        fingerprint: Option<&[u8; 32]>,
        slot: Option<&str>,
    ) -> Self {
        fn digest(value: &str) -> String {
            format!("{:x}", Sha256::digest(value.as_bytes()))
        }

        let parent = match slot {
            Some(_) => provenance.and_then(|value| value.workspace_id.as_deref()),
            None => Some(supervisor.config.sandbox_id.as_str()),
        };
        Self {
            action,
            operation_digest: digest(operation),
            payload_digest: fingerprint.map(|value| crate::command::hex(value)),
            boot: supervisor.boot_id().into(),
            home: supervisor.config.home_identity.as_deref().map(digest),
            runtime_generation: supervisor.config.generation,
            slot_digest: slot.map(digest),
            parent_scope_digest: parent.map(digest),
            fence,
            originating_fence: provenance.map(|value| value.originating_fence),
            presented_owner_epoch: None,
            confirmed_owner_epoch: None,
            replayed: false,
            started_at: std::time::Instant::now(),
            dispatcher: tracing::dispatcher::get_default(Clone::clone),
            recorded: false,
        }
    }

    pub(crate) fn record<R: Serialize>(mut self, result: &Fenced<R>) {
        self.recorded = true;
        self.emit(result);
    }

    pub(crate) fn interrupted() -> RuntimeError {
        RuntimeError::unavailable(
            "runtime_mutation_interrupted",
            "runtime mutation task ended unexpectedly",
        )
    }

    fn emit<R: Serialize>(&self, result: &Fenced<R>) {
        tracing::dispatcher::with_default(&self.dispatcher, || {
            if !tracing::enabled!(tracing::Level::INFO) {
                return;
            }
            let elapsed = self.started_at.elapsed();
            let (outcome_kind, outcome, current_fence, digest) = match result {
                Ok(Ok(receipt)) => (
                    "receipt",
                    "accepted",
                    Some(self.fence),
                    mutation_fingerprint(receipt),
                ),
                Ok(Err(refusal @ MutationRefusal::StaleFence { current_fence })) => (
                    "refusal",
                    "stale_fence",
                    Some(*current_fence),
                    mutation_fingerprint(refusal),
                ),
                Err(error) => (
                    "runtime_failure",
                    error.code.as_str(),
                    None,
                    mutation_fingerprint(&(&error.code, error.retryable)),
                ),
            };
            let outcome_digest = digest.ok().map(|digest| crate::command::hex(&digest));
            tracing::info!(
                action = self.action,
                operation_digest = self.operation_digest.as_str(),
                payload_digest = self.payload_digest.as_deref(),
                protocol_version = cma_runtime_wire::runtime_versions::RUNTIME_CONTRACT_VERSION,
                boot = self.boot.as_str(),
                home = self.home.as_deref(),
                runtime_generation = self.runtime_generation,
                slot_digest = self.slot_digest.as_deref(),
                parent_scope_digest = self.parent_scope_digest.as_deref(),
                fence = self.fence,
                originating_fence = self.originating_fence,
                current_fence,
                presented_owner_epoch = self.presented_owner_epoch,
                confirmed_owner_epoch = self.confirmed_owner_epoch,
                outcome_kind,
                outcome,
                replayed = self.replayed,
                outcome_digest = outcome_digest.as_deref(),
                duration_ms = elapsed.as_millis() as u64,
                duration_us = elapsed.as_micros() as u64,
                "runtime fenced mutation"
            );
        });
    }
}

impl Drop for MutationObservation {
    fn drop(&mut self) {
        if !self.recorded {
            self.emit::<()>(&Err(Self::interrupted()));
        }
    }
}
