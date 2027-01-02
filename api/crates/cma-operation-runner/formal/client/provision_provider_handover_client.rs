use cma_operation_runner::fenced_timeout::provision_provider_handover::{
    provision_provider_handover, CleanupComparison, ProviderHandover as Observation,
    ProviderHandoverAction as Action,
    prepared_cleanup_question, provider_handover_answers, provider_handover_completion,
    provision_provider_handover_result,
};
use cma_sandbox_domain::lease::MajorOpKind;
use vstd::prelude::*;

verus! {

proof fn provision_provider_handover_has_one_answer<
    H, J, C, S, E, F: FnOnce(CleanupComparison<'_, C>) -> bool,
>(
    observed: Observation<'_, H, J, C, S, E>,
    compare: F,
    one: Action<J, C, S, E>,
    other: Action<J, C, S, E>,
)
    requires
        provider_handover_answers(observed, compare),
        provision_provider_handover_result(observed, compare, one),
        provision_provider_handover_result(observed, compare, other),
    ensures one == other,
{
    match observed {
        Observation::Prepared { confirmed, recorded: Ok((engine, Some(Some(recorded)))) } => {
            let pair = prepared_cleanup_question(engine, &confirmed, &recorded);
            let first = choose |same: bool| compare.ensures((pair,), same)
                && one == if same { Action::CompareJournal(Some(confirmed)) } else { Action::Pending };
            let second = choose |same: bool| compare.ensures((pair,), same)
                && other == if same { Action::CompareJournal(Some(confirmed)) } else { Action::Pending };
            assert(first == second);
        },
        Observation::Checkpoint { kind, journal: Some(proved), cleanup } => {
            let pair = CleanupComparison::Journal(
                proved, match cleanup { Some(value) => Some(&value), None => None },
            );
            let next = provider_handover_completion(kind, cleanup);
            let first = choose |same: bool| compare.ensures((pair,), same)
                && one == if same { next } else { Action::Pending };
            let second = choose |same: bool| compare.ensures((pair,), same)
                && other == if same { next } else { Action::Pending };
            assert(first == second);
        },
        _ => {},
    }
}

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
    let raised = original + 1;
    let mismatch = Observation::Prepared {
        confirmed: original,
        recorded: Ok((true, Some(Some(foreign)))),
    };
    let retained = Observation::Prepared {
        confirmed: original,
        recorded: Ok((true, Some(Some(original)))),
    };
    let legacy = Observation::Prepared {
        confirmed: original,
        recorded: Ok((false, Some(Some(raised)))),
    };
    let blocked = Observation::Checkpoint {
        kind: MajorOpKind::ClaimPreparedSandbox,
        journal: Some(Some(&foreign)),
        cleanup: Some(original),
    };
    let absent = Observation::Checkpoint {
        kind: MajorOpKind::ProvisionSandbox,
        journal: Some(None),
        cleanup: None,
    };
    proof {
        match mismatch {
            Observation::Prepared { confirmed, recorded: Ok((engine, Some(Some(recorded)))) } => {
                assert(compare_checkpoint.ensures(
                    (prepared_cleanup_question(engine, &confirmed, &recorded),),
                    false,
                ));
            },
            _ => {},
        }
        match retained {
            Observation::Prepared { confirmed, recorded: Ok((engine, Some(Some(recorded)))) } => {
                assert(compare_checkpoint.ensures(
                    (prepared_cleanup_question(engine, &confirmed, &recorded),),
                    true,
                ));
            },
            _ => {},
        }
        match legacy {
            Observation::Prepared { confirmed, recorded: Ok((engine, Some(Some(recorded)))) } => {
                assert(compare_checkpoint.ensures(
                    (prepared_cleanup_question(engine, &confirmed, &recorded),),
                    true,
                ));
            },
            _ => {},
        }
        match blocked {
            Observation::Checkpoint { journal: Some(proved), cleanup, .. } => {
                let pair = CleanupComparison::Journal(
                    proved, match cleanup { Some(value) => Some(&value), None => None },
                );
                assert(compare_checkpoint.ensures((pair,), false));
            },
            _ => {},
        }
        match absent {
            Observation::Checkpoint { journal: Some(proved), cleanup, .. } => {
                let pair = CleanupComparison::Journal(
                    proved, match cleanup { Some(value) => Some(&value), None => None },
                );
                assert(compare_checkpoint.ensures((pair,), true));
            },
            _ => {},
        }
    }
    let mismatch = provision_provider_handover::<u16, u32, u64, u32, u8>(mismatch, compare_checkpoint);
    let retained = provision_provider_handover::<u16, u32, u64, u32, u8>(retained, compare_checkpoint);
    let legacy = provision_provider_handover::<u16, u32, u64, u32, u8>(legacy, compare_checkpoint);
    let blocked = provision_provider_handover::<u16, u32, u64, u32, u8>(blocked, compare_checkpoint);
    let absent = provision_provider_handover::<u16, u32, u64, u32, u8>(absent, compare_checkpoint);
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
