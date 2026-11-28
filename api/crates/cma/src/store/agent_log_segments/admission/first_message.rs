use layer2_core::sandbox::{store::AgentAdmission, AgentOrigin};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AdmissionPath {
    NoFirstMessage,
    CommonLaunch,
    Onboarding,
    NonLifecycle,
    WriterDisabled,
    MissingOrdinaryOwner,
}

impl AdmissionPath {
    pub(super) fn classify(
        admission: &AgentAdmission,
        common_launch: bool,
        onboarding_writer_enabled: bool,
    ) -> Self {
        let path = match () {
            _ if admission.first_message.is_none() => Self::NoFirstMessage,
            _ if common_launch => Self::CommonLaunch,
            _ if !matches!(admission.origin, AgentOrigin::Lifecycle { .. }) => Self::NonLifecycle,
            _ if !onboarding_writer_enabled => Self::WriterDisabled,
            _ if admission
                .created_by
                .as_ref()
                .and_then(|actor| actor.ordinary_subject())
                == Some(&admission.owner) =>
            {
                Self::Onboarding
            }
            _ => Self::MissingOrdinaryOwner,
        };
        tracing::debug!(
            ?path,
            onboarding_writer_enabled,
            "Selected first-message admission path"
        );
        path
    }

    pub(super) fn attaches(self) -> bool {
        matches!(self, Self::CommonLaunch | Self::Onboarding)
    }
}
