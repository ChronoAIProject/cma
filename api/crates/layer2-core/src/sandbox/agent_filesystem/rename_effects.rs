//! Effects for the existing Agent File rename operation.

use super::{
    AccessPurpose, AgentFileError, AgentFileService, AgentId, AuthorizedResource, CallerContext,
    ResourceCapability, RuntimeHandle, SystemTime, generation, public_path, runtime,
    runtime_request,
};
use crate::Caller;
use layer3_adapter::{AdapterError, AgentFileRenameReceipt, AgentFileRenameRequest};

pub struct AuthorizedFileRename<'a> {
    service: &'a AgentFileService,
    id: &'a AgentId,
    authorized: AuthorizedResource,
}

pub struct PreparedFileRename<'a> {
    authority: AuthorizedFileRename<'a>,
    request: AgentFileRenameRequest,
}

pub enum FileRenameFault {
    File(AgentFileError),
    Rejected(String),
}

impl AgentFileService {
    // formal: core — Use the same OperateAgent mutation request and lower mounted-home gate. | AgentFileService::authorize
    pub async fn authorize_rename<'a>(
        &'a self,
        caller: &Caller,
        context: Option<&CallerContext>,
        credential: Option<&str>,
        id: &'a AgentId,
    ) -> Result<AuthorizedFileRename<'a>, AgentFileError> {
        let authorized = self
            .authorize(
                caller,
                context,
                credential,
                id,
                ResourceCapability::OperateAgent,
                AccessPurpose::Mutation {
                    started_at: SystemTime::now(),
                },
            )
            .await?;
        Ok(AuthorizedFileRename {
            service: self,
            id,
            authorized,
        })
    }
}

impl<'a> AuthorizedFileRename<'a> {
    // formal: core — Validate the destination before the mounted source, then preserve the exact request from the original owner scope. | runtime_request
    pub fn prepare_source(
        self,
        path: &str,
        destination: &str,
    ) -> Result<PreparedFileRename<'a>, AgentFileError> {
        public_path(self.id, destination, true)?;
        let request = runtime_request(
            &self.authorized.snapshot.lineage.sandbox,
            self.id,
            path,
            true,
            |sandbox, boot_id| {
                Ok(AgentFileRenameRequest {
                    owner_access: self
                        .authorized
                        .decision
                        .allows(ResourceCapability::ManageSharing),
                    protected_paths: Vec::new(),
                    sandbox_id: sandbox.id.to_string(),
                    runtime_generation: generation(sandbox)?,
                    boot_id,
                    path: path.into(),
                    new_path: destination.into(),
                })
            },
        )?;
        Ok(PreparedFileRename {
            authority: self,
            request,
        })
    }

    // formal: core — Revalidate the original OperateAgent fence and mounted binding. | AgentFileService::finish
    async fn revalidate(&self) -> Result<(), AgentFileError> {
        self.service
            .finish(&self.authorized, self.id, ResourceCapability::OperateAgent)
            .await
    }
}

impl PreparedFileRename<'_> {
    // formal: core — Validate the exact Wire request, then revalidate before hydration and send and only again after success. | AgentFileRenameRequest::valid_paths, AgentFileService::finish
    pub async fn send(self) -> Result<AgentFileRenameReceipt, FileRenameFault> {
        if !self.request.valid_paths() {
            return Err(FileRenameFault::File(AgentFileError::Invalid));
        }
        self.authority
            .revalidate()
            .await
            .map_err(FileRenameFault::File)?;
        let service = self.authority.service;
        let sandbox = &self.authority.authorized.snapshot.lineage.sandbox;
        service
            .hydrate_runtime(sandbox)
            .await
            .map_err(FileRenameFault::File)?;
        let handle = RuntimeHandle(runtime(sandbox).map_err(FileRenameFault::File)?);
        let response = service
            .adapter
            .rename_agent_file(&handle, &self.request)
            .await
            .map_err(|error| match error {
                AdapterError::Rejected(detail) => FileRenameFault::Rejected(detail),
                error => FileRenameFault::File(error.into()),
            })?;
        self.authority
            .revalidate()
            .await
            .map_err(FileRenameFault::File)?;
        Ok(response)
    }
}

// formal: core — Delegate every other rejected detail to the existing adapter error conversion. | AgentFileError::from
pub fn remaining_rename_rejection(detail: String) -> AgentFileError {
    AdapterError::Rejected(detail).into()
}
