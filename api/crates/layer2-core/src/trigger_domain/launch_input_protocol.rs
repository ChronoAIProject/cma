//! Immutable admission selection; process flags never reinterpret accepted work.
use super::{Launch, LaunchServiceError, TriggerError};
use crate::profiles::content_digest;

/// Immutable public association; it carries no execution authority or input content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchFirstMessageCommand {
    pub agent_id: crate::AgentId,
    pub command_id: crate::ids::AgentCommandId,
    pub response_id: crate::ids::AgentResponseId,
}

pub use cma_sandbox_domain::retained_launch_protocol::LaunchInputProtocol;

pub trait LaunchInputProtocolPolicy: Sized {
    fn capture(launch: &Launch) -> Result<Self, LaunchServiceError>;
    fn require_launch(&self, launch: &Launch) -> Result<(), TriggerError>;
}

impl LaunchInputProtocolPolicy for LaunchInputProtocol {
    fn capture(launch: &Launch) -> Result<Self, LaunchServiceError> {
        let initiation = launch
            .initiation
            .as_ref()
            .ok_or(LaunchServiceError::Forbidden)?;
        let value = Self::from_retained_fields(
            launch.id.clone(),
            launch.command_fingerprint.clone(),
            launch.created_at.clone(),
            content_digest(initiation).map_err(|_| LaunchServiceError::Forbidden)?,
        );
        value
            .require_launch(launch)
            .map_err(|_| LaunchServiceError::Forbidden)?;
        Ok(value)
    }

    fn require_launch(&self, launch: &Launch) -> Result<(), TriggerError> {
        let valid = launch.initiation.as_ref().is_some_and(|initiation| {
            matches!(
                initiation.actor(),
                crate::resource_access::ResourceActor::Human { .. }
                    | crate::resource_access::ResourceActor::Api { .. }
            ) && initiation.require_launch(launch).is_ok()
                && content_digest(initiation).ok().as_deref() == Some(self.initiation_sha256())
        });
        if !self.binds_launch(&launch.id, &launch.command_fingerprint, &launch.created_at) || !valid
        {
            return Err(TriggerError::new(
                "invalid_launch_input_protocol",
                "input_protocol",
            ));
        }
        Ok(())
    }
}
