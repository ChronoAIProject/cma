//! Operation execution after the supervisor's authorization and mutation gates.
use super::*;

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
