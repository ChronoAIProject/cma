//! Operation execution after the supervisor's authorization and mutation gates.
use layer3_adapter::wire::v4::RuntimeIdentity;
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::*;
use crate::mutation_ledger::{Fenced, Mutation};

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
                        .runtime_status(layer3_adapter::RuntimeStatusRequest {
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
            RequestFrame::RuntimeStatus(_) | RequestFrame::ToolProxyStatus(_) => {
                unreachable!("status requests observe without mutation")
            }
        }
    }
}

pub(crate) struct MutationObservation {
    action: &'static str,
    operation_digest: String,
    payload_digest: String,
    boot: String,
    home: String,
    slot_digest: Option<String>,
    fence: u64,
    started_at: std::time::Instant,
}

impl MutationObservation {
    pub(crate) fn new(
        mutation: &Mutation,
        runtime: &RuntimeIdentity,
        slot: Option<&str>,
        fence: u64,
    ) -> Self {
        Self {
            action: mutation.action,
            operation_digest: format!("{:x}", Sha256::digest(mutation.rt_op_id.as_bytes())),
            payload_digest: crate::command::hex(&mutation.fingerprint),
            boot: runtime.boot_id.clone(),
            home: format!("{:x}", Sha256::digest(runtime.home_identity.as_bytes())),
            slot_digest: slot.map(|slot| format!("{:x}", Sha256::digest(slot.as_bytes()))),
            fence,
            started_at: std::time::Instant::now(),
        }
    }

    pub(crate) fn record<R: Serialize>(&self, result: &Fenced<R>) {
        if !tracing::enabled!(tracing::Level::INFO) {
            return;
        }
        let duration_ms = self.started_at.elapsed().as_millis() as u64;
        let (outcome_kind, outcome, digest) = match result {
            Ok(Ok(receipt)) => ("receipt", "accepted", mutation_fingerprint(receipt)),
            Ok(Err(refusal)) => ("refusal", "stale_fence", mutation_fingerprint(refusal)),
            Err(error) => (
                "runtime_failure",
                error.code.as_str(),
                mutation_fingerprint(&(&error.code, error.retryable)),
            ),
        };
        let outcome_digest = digest.ok().map(|digest| crate::command::hex(&digest));
        tracing::info!(
            action = self.action,
            operation_digest = self.operation_digest.as_str(),
            payload_digest = self.payload_digest.as_str(),
            boot = self.boot.as_str(),
            home = self.home.as_str(),
            slot_digest = self.slot_digest.as_deref(),
            fence = self.fence,
            outcome_kind,
            outcome,
            outcome_digest = outcome_digest.as_deref(),
            duration_ms,
            "runtime fenced mutation"
        );
    }
}

#[cfg(test)]
mod mutation_observation_tests {
    use super::*;
    use crate::mutation_ledger::{Descendants, MutationLifetime, MutationScope};
    use layer3_adapter::wire::v4::MutationRefusal;

    #[derive(Clone, Default)]
    struct Log(Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for Log {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn runtime_mutation_observation_correlates_a_redacted_receipt_and_refusal() {
        let slot = AgentSlot::new("fixture-private-slot");
        let mutation = Mutation {
            scope: MutationScope::AgentSlot {
                workspace: "workspace".into(),
                slot: slot.as_str().into(),
            },
            action: "open_agent",
            rt_op_id: "a".repeat(64),
            originating_fence: 1,
            fingerprint: [2; 32],
            descendants: Descendants::Preserve,
            lifetime: MutationLifetime::Home,
            historical_workspace: None,
            historical_worktree: None,
        };
        let runtime = RuntimeIdentity {
            sandbox_id: "fixture".into(),
            generation: 1,
            home_identity: "fixture-private-home".into(),
            boot_id: "fixture-boot".into(),
        };
        let observation = MutationObservation::new(&mutation, &runtime, Some(slot.as_str()), 3);
        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_max_level(tracing::Level::INFO)
            .with_writer(move || writer.clone())
            .finish();
        let receipt = "fixture-private-receipt";
        let refusal = MutationRefusal::StaleFence { current_fence: 4 };
        tracing::subscriber::with_default(subscriber, || {
            observation.record(&Ok(Ok(receipt)));
            let rejected: Fenced<&str> = Ok(Err(refusal.clone()));
            observation.record(&rejected);
        });
        let output = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        let lines: Vec<_> = output.lines().collect();
        assert_eq!(lines.len(), 2);
        for (line, kind, digest) in [
            (lines[0], "receipt", mutation_fingerprint(&receipt).unwrap()),
            (lines[1], "refusal", mutation_fingerprint(&refusal).unwrap()),
        ] {
            assert!(line.contains(&format!("outcome_kind=\"{kind}\"")), "{line}");
            assert!(line.contains(&crate::command::hex(&digest)), "{line}");
            assert!(
                line.contains(observation.slot_digest.as_ref().unwrap()),
                "{line}"
            );
            assert!(line.contains("fence=3"), "{line}");
            assert!(!line.contains("fixture-private"), "{line}");
        }
        assert!(lines[1].contains("outcome=\"stale_fence\""));
    }
}
