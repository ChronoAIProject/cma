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

pub open spec fn revive_in_flight_rule<L>(operation: Option<(MajorOpKind, L)>, revive: Option<L>) -> bool {
    match revive {
        Some(lease) => operation == Some((MajorOpKind::ReviveSandbox, lease)),
        None => operation matches Some(other) ==> other.0 != MajorOpKind::ReviveSandbox,
    }
}

#[verifier::prophetic]
pub open spec fn lease_column_rule<L, F: Fn(&L, &L) -> bool>(current: Option<&L>, next: Option<&L>, same: F, column: LeaseColumn<&L>) -> bool {
    match column {
        LeaseColumn::Omitted => (current is None && next is None) || (current is Some && next is Some && same.ensures((current->0, next->0), true)),
        LeaseColumn::Set(lease) => {
            &&& lease == next
            &&& current is Some || next is Some
            &&& (current is Some && next is Some) ==> same.ensures((current->0, next->0), false)
        },
    }
}

/// The caller compares the record, because later writers may change it.
pub open spec fn admitted_field_stored(field: AdmittedField) -> bool {
    field.name@ == "record"@ || field.stored == Some(true)
}

pub open spec fn reset_field_gone(present: Seq<bool>, i: int) -> bool {
    !present[i]
}

pub open spec fn revive_row_confirmed(row: ReviveRow) -> bool {
    &&& forall |i: int| 0 <= i < row.fields@.len() ==> #[trigger] admitted_field_stored(row.fields@[i])
    &&& forall |i: int| 0 <= i < row.reset_present@.len() ==> #[trigger] reset_field_gone(row.reset_present@, i)
}

pub open spec fn revive_confirmed_rule(admitted: bool, row: Option<ReviveRow>, confirmed: bool) -> bool {
    let stored = match row { Some(row) => revive_row_confirmed(row), None => false };
    confirmed == (!admitted || stored)
}
}
