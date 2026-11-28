//! Bounded diagnostics for lifecycle sweeps.

use std::{cell::Cell, future::Future};

use layer2_core::sandbox::{
    agent_capacity_recovery::ports::RecoveryError,
    store::{SandboxStoreError, WorkAuthorityFailure},
};

macro_rules! codes {
    ($name:ident { $($variant:ident => $code:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum $name {
            $($variant),+
        }

        impl $name {
            pub(super) const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $code),+
                }
            }
        }
    };
}

codes!(SweepWorker {
    Sandboxes => "sandboxes", Workspaces => "workspaces",
    CapacityRecovery => "agent_capacity_recovery",
});

codes!(Phase {
    Scan => "scan", Claim => "claim", ParentFence => "parent_fence",
    ParentRead => "parent_read", Renewal => "renewal", Execute => "execute",
    Settlement => "settlement", FollowupRead => "followup_read",
    Presence => "presence", Discovery => "discovery", CandidateValidation => "candidate_validation",
});

codes!(Reason {
    AcquireTimeout => "acquire_timeout", RetryExhausted => "retry_exhausted",
    ParentMissing => "parent_missing",
    ParentReadTimeout => "parent_read_timeout", RenewalTimeout => "renewal_timeout",
    RenewalRefused => "renewal_refused", RenewalError => "renewal_error",
    AuthorityClosed => "authority_closed", InvalidGrant => "invalid_grant",
    CommitUnknown => "commit_unknown", Driver => "driver",
    InvalidEvidence => "invalid_evidence", Other => "other",
});

codes!(CauseClass {
    Conflict => "conflict", Unavailable => "unavailable", NotFound => "not_found",
    Corrupt => "corrupt", InvalidPage => "invalid_page",
    InvalidEvidence => "invalid_evidence", Other => "other",
});

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SweepFailure {
    pub(crate) phase: Phase,
    pub(crate) reason: Reason,
    pub(crate) cause_class: CauseClass,
}

impl SweepFailure {
    fn store(phase: Phase, reason: Reason, error: &SandboxStoreError) -> Self {
        let cause_class = match error {
            SandboxStoreError::Conflict
            | SandboxStoreError::SequenceConflict
            | SandboxStoreError::WorkspaceRecoveryConflict => CauseClass::Conflict,
            SandboxStoreError::Unavailable(_) => CauseClass::Unavailable,
            SandboxStoreError::NotFound => CauseClass::NotFound,
            SandboxStoreError::Corrupt(_) => CauseClass::Corrupt,
            SandboxStoreError::InvalidPage => CauseClass::InvalidPage,
            _ => CauseClass::Other,
        };
        Self {
            phase,
            reason,
            cause_class,
        }
    }

    pub(super) fn recovery(phase: Phase, error: RecoveryError) -> Self {
        let (reason, cause_class) = match error {
            RecoveryError::InvalidEvidence => {
                (Reason::InvalidEvidence, CauseClass::InvalidEvidence)
            }
            RecoveryError::Unavailable => (Reason::Other, CauseClass::Unavailable),
            RecoveryError::Conflict => (Reason::Other, CauseClass::Conflict),
            _ => (Reason::Other, CauseClass::Other),
        };
        Self {
            phase,
            reason,
            cause_class,
        }
    }
}

pub(crate) struct SweepStoreError {
    source: SandboxStoreError,
    pub(crate) failure: SweepFailure,
}

impl SweepStoreError {
    pub(super) fn new(phase: Phase, reason: Reason, source: SandboxStoreError) -> Self {
        let failure = SweepFailure::store(phase, reason, &source);
        Self { source, failure }
    }

    pub(super) fn acquire_timeout() -> Self {
        Self::new(
            Phase::Claim,
            Reason::AcquireTimeout,
            SandboxStoreError::Unavailable("work acquisition acknowledgement timed out".into()),
        )
    }

    pub(crate) fn into_store_error(self) -> SandboxStoreError {
        self.source
    }
}

tokio::task_local! {
    static FAILURE_DETAIL: Cell<Option<(Phase, Reason)>>;
}

/// Carry closed details through an existing store port that returns only the
/// compatibility error. The scope is local to one operation, including retries.
pub(crate) async fn observe_store<T>(
    phase: Phase,
    work: impl Future<Output = Result<T, SandboxStoreError>>,
) -> Result<T, SweepStoreError> {
    FAILURE_DETAIL
        .scope(Cell::new(None), async {
            work.await.map_err(|error| {
                let (phase, reason) = FAILURE_DETAIL
                    .with(Cell::get)
                    .unwrap_or((phase, Reason::Other));
                SweepStoreError::new(phase, reason, error)
            })
        })
        .await
}

/// Record only when returning a terminal error from the observed operation.
pub(crate) fn note(phase: Phase, reason: Reason) {
    let _ = FAILURE_DETAIL.try_with(|detail| {
        if detail.get().is_none() {
            detail.set(Some((phase, reason)));
        }
    });
}

pub(super) fn authority_reason(failure: &WorkAuthorityFailure) -> Reason {
    match failure {
        WorkAuthorityFailure::Authority(_) => Reason::AuthorityClosed,
        WorkAuthorityFailure::RenewalTimeout => Reason::RenewalTimeout,
        WorkAuthorityFailure::RenewalRefused => Reason::RenewalRefused,
        WorkAuthorityFailure::Renewal(_) => Reason::RenewalError,
        WorkAuthorityFailure::InvalidGrant(_) => Reason::InvalidGrant,
        WorkAuthorityFailure::Execution(_) => Reason::Other,
    }
}

pub(super) fn authority_error(failure: WorkAuthorityFailure) -> SandboxStoreError {
    let reason = authority_reason(&failure);
    if !matches!(failure, WorkAuthorityFailure::Execution(_)) {
        note(Phase::Renewal, reason);
    }
    failure.into_store_error()
}
