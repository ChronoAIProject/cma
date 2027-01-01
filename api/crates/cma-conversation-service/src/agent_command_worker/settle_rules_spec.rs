use super::waiting_rules::{claimable_rule, queue_ended_rule};

verus! {
    pub open spec fn unclaimed_settlement_rule<Code>(unchanged: bool, work: Waiting, now: Option<u64>, attempt: &Attempt<Code>, settled: &Settlement<Code>) -> bool {
        let ended = queue_ended_rule(work.deadline, now, true);
        match settled {
            Settlement::Leave => !unchanged,
            Settlement::TimedOut => unchanged && ended,
            Settlement::Reject(code) => unchanged && !ended && attempt == &Attempt::Reject(*code),
            Settlement::Corrupt => unchanged && !ended && attempt is Finished,
            Settlement::Retry => unchanged && !ended && (attempt is Retry || attempt is RetryAttachment),
        }
    }

    pub open spec fn expired_stop_rule(work: Waiting, now: Option<u64>, leased: Option<HeldClaim<'_>>, own: HeldClaim<'_>, refuses: bool) -> bool {
        let same_claim = leased matches Some(held) && held.agent@ == own.agent@ && held.command@ == own.command@ && held.holder@ == own.holder@ && held.fence == own.fence;
        refuses <==> work.kind is Interrupt && same_claim && claimable_rule(work, now, true) && queue_ended_rule(work.deadline, now, true)
    }

    pub open spec fn claimed_settlement_rule<Code>(work: Waiting, now: Option<u64>, attempt: &Attempt<Code>, settled: &Settlement<Code>) -> bool {
        let ended = queue_ended_rule(work.deadline, now, true);
        let repeats = attempt is Retry || attempt is RetryAttachment;
        match settled {
            Settlement::Leave => false,
            Settlement::TimedOut => repeats && ended,
            Settlement::Retry => repeats && !ended,
            Settlement::Corrupt => attempt is Finished,
            Settlement::Reject(code) => attempt == &Attempt::Reject(*code),
        }
    }

    pub open spec fn release_pause_rule<Code>(attempt: &Attempt<Code>, append: bool, paces: ReleasePaces, pause: u128) -> bool {
        pause as int == if !(attempt is RetryAttachment) { 0 } else if append { vstd::math::max(paces.message as int, paces.least as int) } else { paces.control as int }
    }
}
