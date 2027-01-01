verus! {

pub open spec fn claim_gate_rule<F, C>(claim: Option<F>, erasing: bool, stored: Option<C>, gate: ClaimGate<F, C>) -> bool {
    match (claim, stored) {
        (None, _) => gate is Open,
        (Some(claim), Some(stored)) => gate == (if erasing { ClaimGate::Erasing } else { ClaimGate::Stored(claim, stored) }),
        (Some(_), None) => gate == (if erasing { ClaimGate::<F, C>::Erasing } else { ClaimGate::Open }),
    }
}

pub open spec fn stored_claim_answer_rule<O>(
    decision: FoldedClaimDecision<Vec<u8>>, answer: FoldedClaimOutcome<O>,
) -> bool {
    match decision {
        FoldedClaimDecision::Replay(stored) => answer == FoldedClaimOutcome::<O>::Replayed(stored),
        FoldedClaimDecision::FingerprintMismatch => answer is FingerprintMismatch,
        FoldedClaimDecision::Fallback => answer is Fallback,
    }
}

pub open spec fn retained_change_refuses_rule<T>(keep: bool, revision: u64, admitted: Option<T>, refused: bool) -> bool {
    refused == (keep && (revision == u64::MAX || admitted is Some))
}

pub open spec fn replay_hold_rule(kind: MajorOpKind, fence: Option<FenceCheck>, hold: ReplayHold) -> bool {
    &&& (hold is CheckFence) == (kind is RetireSandbox && fence is None)
    &&& (hold is Held) == (kind is RetireSandbox && fence == Some(FenceCheck::Current))
}

pub open spec fn replay_answer_rule(status: SandboxStatus, sealed: bool, answer: ReplayAnswer) -> bool {
    &&& (answer is CompleteAdmission) == (status is Retiring && !sealed)
    &&& (answer is Retired) == (status is Retired)
}

pub open spec fn replaced_predecessor_rule<L>(lease: Option<L>, admitted: u64, held: u64, predecessor: Option<L>) -> bool {
    predecessor == (if held == admitted { None } else { lease })
}

pub open spec fn seal_fence_rule(admitted: u64, held: u64, stored: Option<u64>, fence: SealFence) -> bool {
    let last = match stored {
        Some(fence) => fence as int,
        None => 0,
    };
    if held != admitted {
        fence == SealFence::BeforeChildren { stored: if held == 0 { None } else { Some((held - 1) as u64) } }
    } else if last == u64::MAX {
        fence is Overflow
    } else if last + 1 != held {
        fence is Conflict
    } else {
        fence == SealFence::WithSeal { stored }
    }
}

pub open spec fn moved_fence_is_written_rule(outcome: PreemptionOutcome, held: u64, written: bool) -> bool {
    written == (match outcome {
        PreemptionOutcome::Applied { fence } => fence == held,
        _ => false,
    })
}

}
