verus! {

/// The question was asked, and its answer is yes.
pub open spec fn yes(answer: Option<bool>) -> bool {
    answer is Some && answer->Some_0
}

/// The question was asked, and its answer is no.
pub open spec fn no(answer: Option<bool>) -> bool {
    answer is Some && !answer->Some_0
}

/// A receiver, its parents and its claim are confirmed, each after the one before it.
pub open spec fn startup_is_held<C, P, L>(facts: &HoldFacts<'_, C, P, L>) -> bool {
    &&& yes(facts.fence)
    &&& facts.claim matches Some(Some(_))
    &&& facts.parents matches Some(Some(_))
    &&& yes(facts.receiver)
}

pub open spec fn startup_hold_step_rule<C, P, L>(facts: &HoldFacts<'_, C, P, L>, step: HoldStep<'_, C, P, L>) -> bool {
    if facts.fence is None {
        step is CheckFence
    } else if no(facts.fence) {
        step is Refused
    } else if facts.claim is None {
        step is ReadClaim
    } else if facts.claim->Some_0 is None {
        step is Refused
    } else if facts.parents is None {
        step == HoldStep::<C, P, L>::ReadParents(facts.claim->Some_0->Some_0)
    } else if facts.parents->Some_0 is None {
        step is Refused
    } else if facts.receiver is None {
        step == HoldStep::<C, P, L>::FenceReceiver(facts.claim->Some_0->Some_0)
    } else if no(facts.receiver) {
        step is Refused
    } else if no(facts.incumbent) {
        step is Refused
    } else if yes(facts.incumbent) && facts.parents_pinned is None {
        step == HoldStep::<C, P, L>::PinParents(facts.parents->Some_0->Some_0)
    } else if yes(facts.incumbent) && no(facts.parents_pinned) {
        step is Refused
    } else if facts.lease is None {
        step == HoldStep::<C, P, L>::JudgeLease(facts.claim->Some_0->Some_0)
    } else if facts.lease->Some_0 is None {
        step is Refused
    } else if facts.incumbent is None {
        step == HoldStep::<C, P, L>::Held(facts.lease->Some_0->Some_0)
    } else if facts.claim_pinned is None {
        step == HoldStep::<C, P, L>::PinClaim(facts.claim->Some_0->Some_0)
    } else if no(facts.claim_pinned) {
        step is Refused
    } else if facts.written is None {
        step == HoldStep::<C, P, L>::WriteLease(facts.lease->Some_0->Some_0)
    } else if no(facts.written) {
        step is Refused
    } else {
        step == HoldStep::<C, P, L>::Renewed(facts.lease->Some_0->Some_0)
    }
}

pub open spec fn startup_parents_found_rule<S, W, T>(
    sandbox: Option<S>, workspace: Option<W>, worktree: Option<T>, found: Option<(S, W, T)>,
) -> bool {
    match found {
        None => sandbox is None || workspace is None || worktree is None,
        Some(parents) => sandbox == Some(parents.0) && workspace == Some(parents.1) && worktree == Some(parents.2),
    }
}

pub open spec fn startup_receiver_step_rule<F, A>(
    owner: Option<F>, served: Option<&A>, named: bool, fenced: Option<bool>, still_served: Option<bool>,
    step: ReceiverStep<'_, F, A>,
) -> bool {
    if owner is None {
        step == ReceiverStep::<F, A>::Answer(named)
    } else if served is None || !named || no(fenced) {
        step matches ReceiverStep::Answer(answer) && !answer
    } else if fenced is None {
        step == ReceiverStep::<F, A>::FenceOwner(owner->Some_0, served->Some_0)
    } else {
        match still_served {
            None => step == ReceiverStep::<F, A>::AskAgain(served->Some_0),
            Some(still) => step == ReceiverStep::<F, A>::Answer(still),
        }
    }
}

/// The stored row of an Agent, as far as it shows a written startup.
pub ghost struct ShownStartup<L, E> {
    pub agent: Seq<char>,
    pub status: Seq<char>,
    pub owner: Seq<char>,
    pub sandbox: Seq<char>,
    pub workspace: Seq<char>,
    pub worktree: Seq<char>,
    pub lease: L,
    pub until_ms: int,
    pub receiver_epoch: E,
}

pub open spec fn startup_is_shown<L, E>(terms: StartupPostimage<'_, L, E>, row: ShownStartup<L, E>, now_ms: int) -> bool {
    &&& row.status == terms.status@ && row.until_ms > now_ms
    &&& row.agent == terms.row.agent@ && row.owner == terms.row.owner@
    &&& row.sandbox == terms.row.sandbox@ && row.workspace == terms.row.workspace@ && row.worktree == terms.row.worktree@
    &&& row.lease == terms.row.lease && row.receiver_epoch == terms.row.receiver_epoch
}

pub open spec fn startup_postimage_rule<L, E>(written: WrittenStartup<'_, L, E>, terms: StartupPostimage<'_, L, E>) -> bool {
    forall |row: ShownStartup<L, E>, now_ms: int| #[trigger] startup_is_shown(terms, row, now_ms) <==> {
        &&& row.agent == written.agent@ && row.status == "starting"@ && row.owner == written.owner@
        &&& row.sandbox == written.sandbox@ && row.workspace == written.workspace@ && row.worktree == written.worktree@
        &&& row.lease == written.lease && row.receiver_epoch == written.receiver_epoch && row.until_ms > now_ms
    }
}

pub open spec fn startup_unknown_step_rule<V>(facts: &UnknownFacts<'_, V>, step: UnknownStep<'_, V>) -> bool {
    match facts.written {
        None => step is Unknown,
        Some(written) => if facts.shown is None {
            step == UnknownStep::ReadPostimage(written)
        } else if no(facts.shown) {
            step is Unknown
        } else if facts.owned && facts.current is None {
            step is AskReceiver
        } else if facts.owned && no(facts.current) {
            step is Unknown
        } else {
            step == UnknownStep::Accept(written)
        },
    }
}

}
