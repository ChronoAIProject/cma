use layer2_core::sandbox::{
    store::{AgentAdmission, SandboxStoreError},
    AgentOrigin,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AdmissionPath {
    NoFirstMessage,
    CommonLaunch,
    Onboarding,
    NonLifecycle,
}

impl AdmissionPath {
    pub(super) fn classify(
        admission: &AgentAdmission,
        common_launch: bool,
    ) -> Result<Self, SandboxStoreError> {
        let path = match () {
            _ if admission.first_message.is_none() => Self::NoFirstMessage,
            _ if common_launch => Self::CommonLaunch,
            _ if !matches!(admission.origin, AgentOrigin::Lifecycle { .. }) => Self::NonLifecycle,
            _ if admission
                .created_by
                .as_ref()
                .and_then(|actor| actor.ordinary_subject())
                == Some(&admission.owner) =>
            {
                Self::Onboarding
            }
            _ => {
                tracing::debug!(
                    "Refused lifecycle first message without trusted owner attribution"
                );
                return Err(SandboxStoreError::FirstMessageAttributionInvalid);
            }
        };
        tracing::debug!(?path, "Selected first-message admission path");
        Ok(path)
    }

    pub(super) fn attaches(self) -> bool {
        matches!(self, Self::CommonLaunch | Self::Onboarding)
    }
}
