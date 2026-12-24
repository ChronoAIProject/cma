#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CapacityKind {
    #[error("registration capacity is unavailable")]
    Registrations,
    #[error("retained home capacity is unavailable")]
    RetainedHomes,
    #[error("active session capacity is unavailable")]
    ActiveSessions,
}

impl CapacityKind {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Registrations => "registration_closed",
            Self::RetainedHomes => "sandbox_capacity_unavailable",
            Self::ActiveSessions => "session_capacity_unavailable",
        }
    }
    pub const fn guidance(self) -> &'static str {
        match self {
            Self::Registrations => {
                "New sign-ups are temporarily closed. Existing accounts are unaffected."
            }
            Self::RetainedHomes => "Sandbox capacity is temporarily unavailable. Retry later.",
            Self::ActiveSessions => {
                "Active session capacity is temporarily unavailable. Retry later."
            }
        }
    }
}
