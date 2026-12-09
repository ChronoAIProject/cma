use super::*;
use layer3_adapter::{AgentFileRenameReceipt, AgentFileRenameRequest};

impl AgentFileService {
    pub fn with_file_rename(mut self: Arc<Self>, enabled: bool) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("configure file rename before sharing file service")
            .rename_enabled = enabled;
        self
    }

    pub fn file_rename_enabled(&self) -> bool {
        self.rename_enabled
    }

    pub async fn rename(
        &self,
        caller: &crate::Caller,
        context: Option<&CallerContext>,
        credential: Option<&str>,
        agent_id: &AgentId,
        (path, new_path): (&str, &str),
    ) -> Result<AgentFileRenameReceipt, AgentFileError> {
        let authorized = self
            .authorize(
                caller,
                context,
                credential,
                agent_id,
                ResourceCapability::OperateAgent,
                AccessPurpose::Mutation {
                    started_at: SystemTime::now(),
                },
            )
            .await?;
        if !self.rename_enabled {
            return Err(AgentFileError::RenameDisabled);
        }
        public_path(agent_id, new_path, true)?;
        let request = runtime_request(
            &authorized.snapshot.lineage.sandbox,
            agent_id,
            path,
            true,
            |sandbox, boot_id| {
                let request = AgentFileRenameRequest {
                    owner_access: authorized
                        .decision
                        .allows(ResourceCapability::ManageSharing),
                    protected_paths: Vec::new(),
                    sandbox_id: sandbox.id.to_string(),
                    runtime_generation: generation(sandbox)?,
                    boot_id,
                    path: path.into(),
                    new_path: new_path.into(),
                };
                if !request.valid_paths() {
                    return Err(AgentFileError::Invalid);
                }
                Ok(request)
            },
        )?;
        self.finish(&authorized, agent_id, ResourceCapability::OperateAgent)
            .await?;
        self.hydrate_runtime(&authorized.snapshot.lineage.sandbox)
            .await?;
        let response = self
            .adapter
            .rename_agent_file(
                &RuntimeHandle(runtime(&authorized.snapshot.lineage.sandbox)?),
                &request,
            )
            .await
            .map_err(|error| match &error {
                AdapterError::Rejected(detail) if detail.starts_with("file_name_taken:") => {
                    AgentFileError::NameTaken
                }
                AdapterError::Rejected(detail) if detail.starts_with("filesystem_permission:") => {
                    AgentFileError::RenamePermission
                }
                _ => error.into(),
            })?;
        self.finish(&authorized, agent_id, ResourceCapability::OperateAgent)
            .await?;
        Ok(response)
    }
}
