//! Select and qualify the original provider checkpoint after rollback Home capture.

use cma_sandbox_domain::lease::MajorOpKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provision_provider_handover_spec.rs");

/// The exact provider and Store values reached by one rollback stage.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProviderHandover<'a, Home, Journal, Cleanup, Startup, Error> {
    Begin {
        kind: MajorOpKind,
        detached: Option<Cleanup>,
        prepared: Option<Cleanup>,
    },
    NativeHome(Option<&'a Home>),
    Journaled(Result<bool, Error>),
    JournalOpened(Result<Journal, Error>),
    Claim(Result<Option<Option<Cleanup>>, Error>),
    Prepared {
        confirmed: Cleanup,
        recorded: Result<(bool, Option<Option<Cleanup>>), Error>,
    },
    Checkpoint {
        kind: MajorOpKind,
        journal: Option<Option<&'a Cleanup>>,
        cleanup: Option<Cleanup>,
    },
    Startup(Option<Cleanup>, Result<Startup, Error>),
}

/// The original pair for the provider-owned cleanup comparison.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CleanupComparison<'a, Cleanup> {
    PreparedEngine(&'a Cleanup, &'a Cleanup),
    PreparedLegacy(&'a Cleanup, &'a Cleanup),
    Journal(Option<&'a Cleanup>, Option<&'a Cleanup>),
}

/// The next read or the exact result of the handover.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProviderHandoverAction<Journal, Cleanup, Startup, Error> {
    CheckNativeHome,
    ReadJournal,
    OpenClaim,
    ReadClaim(Journal),
    ReadPrepared(Cleanup),
    CompareJournal(Option<Cleanup>),
    ReadStartup(Option<Cleanup>),
    Captured(Option<Cleanup>, Option<Startup>),
    Pending,
    Conflict,
    Refuse(Error),
}

/// Rule — Keep detached cleanup first, read only the selected journal or Prepared checkpoint, and qualify it before reading startup.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    requires provider_handover_answers(observed, compare),
    ensures provision_provider_handover_result(observed, compare, action),
))]
pub fn provision_provider_handover<Home, Journal, Cleanup, Startup, Error>(
    observed: ProviderHandover<'_, Home, Journal, Cleanup, Startup, Error>,
    compare: impl FnOnce(CleanupComparison<'_, Cleanup>) -> bool,
) -> ProviderHandoverAction<Journal, Cleanup, Startup, Error> {
    use ProviderHandover as Observation;
    use ProviderHandoverAction as Action;

    match observed {
        Observation::Begin {
            detached: Some(cleanup),
            ..
        } => Action::CompareJournal(Some(cleanup)),
        Observation::Begin {
            kind: MajorOpKind::ProvisionSandbox,
            ..
        } => Action::CheckNativeHome,
        Observation::Begin {
            kind: MajorOpKind::ClaimPreparedSandbox,
            prepared,
            ..
        } => match prepared {
            Some(confirmed) => Action::ReadPrepared(confirmed),
            None => Action::Conflict,
        },
        Observation::NativeHome(Some(_)) => Action::ReadJournal,
        Observation::Begin { .. }
        | Observation::NativeHome(None)
        | Observation::Journaled(Ok(false))
        | Observation::Claim(Ok(None | Some(None))) => Action::CompareJournal(None),
        Observation::Journaled(Ok(true)) => Action::OpenClaim,
        Observation::JournalOpened(Ok(journal)) => Action::ReadClaim(journal),
        Observation::Claim(Ok(Some(Some(cleanup)))) => Action::CompareJournal(Some(cleanup)),
        Observation::Prepared {
            confirmed,
            recorded: Ok((engine, Some(Some(recorded)))),
        } => {
            let comparison = if engine {
                CleanupComparison::PreparedEngine(&confirmed, &recorded)
            } else {
                CleanupComparison::PreparedLegacy(&confirmed, &recorded)
            };
            if compare(comparison) {
                Action::CompareJournal(Some(confirmed))
            } else {
                Action::Pending
            }
        }
        Observation::Prepared {
            recorded: Ok((_, None | Some(None))),
            ..
        } => Action::Pending,
        Observation::Checkpoint {
            kind,
            journal,
            cleanup,
        } => {
            if let Some(proved) = journal {
                if !compare(CleanupComparison::Journal(proved, cleanup.as_ref())) {
                    return Action::Pending;
                }
            }
            if matches!(kind, MajorOpKind::ClaimPreparedSandbox) {
                Action::ReadStartup(cleanup)
            } else {
                Action::Captured(cleanup, None)
            }
        }
        Observation::Startup(cleanup, Ok(startup)) => Action::Captured(cleanup, Some(startup)),
        Observation::Journaled(Err(error))
        | Observation::JournalOpened(Err(error))
        | Observation::Claim(Err(error))
        | Observation::Prepared {
            recorded: Err(error),
            ..
        }
        | Observation::Startup(_, Err(error)) => Action::Refuse(error),
    }
}
