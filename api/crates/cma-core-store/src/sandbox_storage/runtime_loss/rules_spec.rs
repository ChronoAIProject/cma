verus! {
pub open spec fn loss_replacement_rule(matched: u64, stale: Option<bool>, end: LossReplacement) -> bool {
    match end {
        LossReplacement::Stored => matched == 1,
        LossReplacement::ReadFence => matched != 1 && stale is None,
        LossReplacement::Stale => matched != 1 && stale == Some(true),
        LossReplacement::Superseded => matched != 1 && stale == Some(false),
    }
}

pub open spec fn loss_revive_rule(facts: ReviveFacts, revive: LossRevive) -> bool {
    let kept = facts.retains_runtime && facts.suspended && facts.native_claim;
    match revive {
        LossRevive::None => !facts.in_flight,
        LossRevive::Retained => facts.in_flight && kept,
        LossRevive::Direct => facts.in_flight && !kept,
    }
}

pub open spec fn loss_marks_rule(revives: bool, image: bool, retires: bool, marks: Option<LossMarks>) -> bool {
    match marks {
        None => image && !revives,
        Some(marks) => {
            &&& image ==> revives
            &&& marks.revives == revives
            &&& marks.clears_image == !image
            &&& marks.retires == retires
        }
    }
}

pub open spec fn direct_revive_rule(epoch: i64, home: Option<(bool, bool)>, revive: DirectRevive) -> bool {
    &&& revive.epoch == if epoch == 0 { None::<i64> } else { Some(epoch) }
    &&& revive.names_claim == (home == Some((false, true)))
}

pub open spec fn revive_confirmed_rule(admitted: bool, row: Option<ReviveRow>, confirmed: bool) -> bool {
    confirmed == (!admitted || row == Some(ReviveRow { fields_equal: true, reset_absent: true }))
}
}
