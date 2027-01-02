use cma_operation_runner::fenced_timeout::provision_provider_handover::{
    provision_provider_handover, CleanupComparison, ProviderHandover as Observation,
    ProviderHandoverAction as Action,
};
use cma_sandbox_domain::lease::MajorOpKind;
use vstd::prelude::*;

verus! {

spec fn same_checkpoint(left: Option<&u64>, right: Option<&u64>) -> bool {
    match (left, right) {
        (Some(l), Some(r)) => *l == *r,
        _ => left is None && right is None,
    }
}

fn compare_checkpoint(input: CleanupComparison<'_, u64>) -> (equal: bool)
    ensures equal == match input {
        CleanupComparison::PreparedEngine(confirmed, recorded) => *confirmed == *recorded,
        CleanupComparison::PreparedLegacy(confirmed, recorded) => *confirmed <= *recorded,
        CleanupComparison::Journal(left, right) => same_checkpoint(left, right),
    }
{
    match input {
        CleanupComparison::PreparedEngine(confirmed, recorded) => *confirmed == *recorded,
        CleanupComparison::PreparedLegacy(confirmed, recorded) => *confirmed <= *recorded,
        CleanupComparison::Journal(Some(left), Some(right)) => *left == *right,
        CleanupComparison::Journal(left, right) => left.is_none() && right.is_none(),
    }
}

pub fn check_provider_handover(original: u64, foreign: u64, startup: u32, error: u8)
    requires original != foreign, original < u64::MAX,
{
    let detached = provision_provider_handover::<u16, u32, u64, u32, u8>(
        Observation::Begin { kind: MajorOpKind::ProvisionSandbox, detached: Some(original), prepared: Some(foreign) },
        compare_checkpoint,
    );
    let cold = provision_provider_handover::<u16, u32, u64, u32, u8>(
        Observation::Begin { kind: MajorOpKind::ProvisionSandbox, detached: None, prepared: None },
        compare_checkpoint,
    );
    let missing = provision_provider_handover::<u16, u32, u64, u32, u8>(
        Observation::Begin { kind: MajorOpKind::ClaimPreparedSandbox, detached: None, prepared: None },
        compare_checkpoint,
    );
    let mismatch = provision_provider_handover::<u16, u32, u64, u32, u8>(
        Observation::Prepared { confirmed: original, recorded: Ok((true, Some(Some(foreign)))) },
        compare_checkpoint,
    );
    let retained = provision_provider_handover::<u16, u32, u64, u32, u8>(
        Observation::Prepared { confirmed: original, recorded: Ok((true, Some(Some(original)))) },
        compare_checkpoint,
    );
    let legacy = provision_provider_handover::<u16, u32, u64, u32, u8>(
        Observation::Prepared { confirmed: original, recorded: Ok((false, Some(Some(original + 1)))) },
        compare_checkpoint,
    );
    let blocked = provision_provider_handover::<u16, u32, u64, u32, u8>(
        Observation::Checkpoint { kind: MajorOpKind::ClaimPreparedSandbox, journal: Some(Some(&foreign)), cleanup: Some(original) },
        compare_checkpoint,
    );
    let absent = provision_provider_handover::<u16, u32, u64, u32, u8>(
        Observation::Checkpoint { kind: MajorOpKind::ProvisionSandbox, journal: Some(None), cleanup: None },
        compare_checkpoint,
    );
    let complete = provision_provider_handover::<u16, u32, u64, u32, u8>(
        Observation::Startup(Some(original), Ok(startup)),
        compare_checkpoint,
    );
    let fault = provision_provider_handover::<u16, u32, u64, u32, u8>(
        Observation::Startup(Some(original), Err(error)),
        compare_checkpoint,
    );
    let journal = provision_provider_handover::<u16, u32, u64, u32, u8>(
        Observation::JournalOpened(Ok(startup)),
        compare_checkpoint,
    );
    let journal_fault = provision_provider_handover::<u16, u32, u64, u32, u8>(
        Observation::JournalOpened(Err(error)),
        compare_checkpoint,
    );
    let ghost expected =
        detached == Action::CompareJournal(Some(original))
        && cold is CheckNativeHome
        && missing is Conflict
        && mismatch is Pending
        && retained == Action::CompareJournal(Some(original))
        && legacy == Action::CompareJournal(Some(original))
        && blocked is Pending
        && absent == Action::Captured(None, None)
        && complete == Action::Captured(Some(original), Some(startup))
        && fault == Action::Refuse(error)
        && journal == Action::ReadClaim(startup)
        && journal_fault == Action::Refuse(error);
    assert(expected); // checks provision_provider_handover_result with provision_provider_handover_client::check_provider_handover in provider_handover::retains_the_original_cleanup_and_read_order
}

}
