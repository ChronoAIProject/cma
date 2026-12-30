use cma_types::{seconds_from_rfc3339, SandboxId};

use super::MemoryState;
use crate::status::SandboxStatus;
use crate::store::SandboxStoreError;

const MAX_SESSION_ID_BYTES: usize = 128;

impl MemoryState {
    pub fn open_sandbox_session(
        &mut self,
        sandbox_id: &SandboxId,
        session_id: &str,
        lease_expires_at: &str,
        status: Option<SandboxStatus>,
    ) -> Result<(), SandboxStoreError> {
        validate(sandbox_id, session_id, lease_expires_at)?;
        let status = status.ok_or(SandboxStoreError::NotFound)?;
        if status != SandboxStatus::Active {
            return Err(SandboxStoreError::Conflict);
        }
        let key = (sandbox_id.clone(), session_id.to_owned());
        if self.sandbox_sessions.contains_key(&key) {
            return Err(SandboxStoreError::Conflict);
        }
        self.sandbox_sessions
            .insert(key, lease_expires_at.to_owned());
        Ok(())
    }

    pub fn renew_sandbox_session(
        &mut self,
        sandbox_id: &SandboxId,
        session_id: &str,
        lease_expires_at: &str,
    ) -> Result<(), SandboxStoreError> {
        validate(sandbox_id, session_id, lease_expires_at)?;
        let lease = self
            .sandbox_sessions
            .get_mut(&(sandbox_id.clone(), session_id.to_owned()))
            .ok_or(SandboxStoreError::NotFound)?;
        *lease = lease_expires_at.to_owned();
        Ok(())
    }

    pub fn close_sandbox_session(
        &mut self,
        sandbox_id: &SandboxId,
        session_id: &str,
    ) -> Result<(), SandboxStoreError> {
        if sandbox_id.as_str().trim().is_empty()
            || session_id.trim().is_empty()
            || session_id.len() > MAX_SESSION_ID_BYTES
        {
            return Err(SandboxStoreError::InvalidTransaction(
                "sandbox session request is invalid",
            ));
        }
        self.sandbox_sessions
            .remove(&(sandbox_id.clone(), session_id.to_owned()));
        Ok(())
    }

    pub fn has_open_sandbox_session(
        &mut self,
        sandbox_id: &SandboxId,
        observed_at: &str,
    ) -> Result<bool, SandboxStoreError> {
        let observed = seconds_from_rfc3339(observed_at).ok_or(
            SandboxStoreError::InvalidTransaction("sandbox session observation is invalid"),
        )?;
        self.sandbox_sessions.retain(|_, expires_at| {
            seconds_from_rfc3339(expires_at).is_some_and(|expires| expires > observed)
        });
        Ok(self
            .sandbox_sessions
            .iter()
            .any(|((id, _), _)| id == sandbox_id))
    }
}

fn validate(
    sandbox_id: &SandboxId,
    session_id: &str,
    lease_expires_at: &str,
) -> Result<(), SandboxStoreError> {
    if sandbox_id.as_str().trim().is_empty()
        || session_id.trim().is_empty()
        || session_id.len() > MAX_SESSION_ID_BYTES
        || seconds_from_rfc3339(lease_expires_at).is_none()
    {
        return Err(SandboxStoreError::InvalidTransaction(
            "sandbox session request is invalid",
        ));
    }
    Ok(())
}
