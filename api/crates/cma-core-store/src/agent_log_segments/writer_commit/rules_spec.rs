verus! {

#[verifier::prophetic]
pub open spec fn publication_exact_value_rule<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    stored: Option<&'a T>, expected: &'a T, equal: F, same: bool,
) -> bool {
    match stored {
        Some(stored) => equal.ensures((stored, expected), same),
        None => !same,
    }
}

pub open spec fn lineage_kept(current: &Lineage, next: &Lineage) -> bool {
    &&& current.id@ == next.id@
    &&& current.incarnation@ == next.incarnation@
    &&& current.fingerprint@ == next.fingerprint@
    &&& current.worktree@ == next.worktree@
    &&& current.owner@ == next.owner@
    &&& current.sandbox@ == next.sandbox@
    &&& current.workspace@ == next.workspace@
}

pub open spec fn publication_lineage_rule(current: &Lineage, next: &Lineage, same: bool) -> bool {
    same == lineage_kept(current, next)
}

pub open spec fn position_continues(before: AgentPosition, after: AgentPosition, entries: nat) -> bool {
    after.revision >= before.revision && after.last == before.last + entries
}

#[verifier::prophetic]
pub open spec fn publication_basis_rule<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    agents: (&'a A, &'a A), equal: F, current: &Lineage, next: &Lineage,
    positions: (AgentPosition, AgentPosition), captured: &CapturedBasis,
    times: Seq<&str>, recorded: &str, continues: bool,
) -> bool {
    let bound = {
        &&& lineage_kept(current, next)
        &&& current.incarnation@ == captured.incarnation@
        &&& position_continues(positions.0, positions.1, times.len())
        &&& captured.projected == captured.generations
        &&& forall |i: int| 0 <= i < times.len() ==> (#[trigger] times[i])@ == recorded@
    };
    if continues { bound && equal.ensures(agents, true) } else { bound ==> equal.ensures(agents, false) }
}

pub open spec fn publication_source_format_rule(format: PointFormat, source: SourceFormat) -> bool {
    (format is Legacy <==> source is Legacy) && (format is Segmented <==> source is Segmented)
}

pub open spec fn publication_adoption_rule<T>(format: PointFormat, adoption: Option<&T>, fits: bool) -> bool {
    fits == (format is Legacy <==> adoption is Some)
}

pub open spec fn publication_rollover_request_rule<T>(
    adoption: Option<&T>, capacity: AppendCapacity, asks: bool,
) -> bool {
    asks == (adoption is None && capacity is Normal)
}

pub open spec fn publication_rollover_admission_rule<T>(
    adoption: Option<&T>, capacity: AppendCapacity, needed: bool, admits: bool,
) -> bool {
    admits <==> needed && adoption is None && capacity is Normal
}

#[verifier::prophetic]
pub open spec fn publication_recovery_rule<'a, C, F: Fn(&'a C, &'a C) -> bool>(
    change: &RecoveryChange<'a, C>, equal: F, preserved: bool,
) -> bool {
    let kept = change.entries == 0 && change.worktree.0@ == change.worktree.1@ && change.status.0@ != change.status.1@;
    if preserved { kept && equal.ensures(change.conversation, true) } else { kept ==> equal.ensures(change.conversation, false) }
}

#[verifier::prophetic]
pub open spec fn publication_route_rule<'a, P, C, F: Fn(&'a C, &'a C) -> bool>(
    source: SourceFormat, staged: Option<&P>, admission: Option<AdmissionKind>,
    change: &RecoveryChange<'a, C>, equal: F, route: PublicationRoute,
) -> bool {
    let recovery = admission == Some(AdmissionKind::CapacityRecovery);
    match route {
        PublicationRoute::Adopt(permission) => source is Legacy && staged is Some && match permission {
            RolloverPermission::Normal => admission == Some(AdmissionKind::Activation),
            RolloverPermission::LegacyRecovery => recovery && publication_recovery_rule(change, equal, true),
            _ => false,
        },
        PublicationRoute::Continue(permission) => source is Segmented && staged is None && match permission {
            RolloverPermission::Closed => admission is None,
            RolloverPermission::Normal => admission == Some(AdmissionKind::Rollover),
            RolloverPermission::SegmentedRecovery => recovery && publication_recovery_rule(change, equal, true),
            RolloverPermission::LegacyRecovery => false,
        },
        PublicationRoute::Closed => source is Legacy && match admission {
            None => true,
            Some(AdmissionKind::Activation) => staged is None,
            Some(AdmissionKind::CapacityRecovery) => staged is None && publication_recovery_rule(change, equal, true),
            Some(AdmissionKind::Rollover) => false,
        },
        PublicationRoute::Conflict => match source {
            SourceFormat::Legacy => admission == Some(AdmissionKind::Rollover),
            SourceFormat::Segmented => staged is Some || admission == Some(AdmissionKind::Activation),
        },
        PublicationRoute::RecoveryChanged => recovery && publication_recovery_rule(change, equal, false)
            && (source is Segmented ==> staged is None),
    }
}

pub open spec fn publication_stored_source_rule(sequence: u64, through: u64, stored: bool) -> bool {
    stored == (sequence <= through)
}

pub open spec fn publication_queued_source_rule(requested: u64, stored: Option<QueuedSource>, open: bool) -> bool {
    open == (stored == Some(QueuedSource { sequence: requested, consumed: None }))
}

pub open spec fn publication_turn_source_rule(
    sequence: u64, active: Option<u64>, completed: Option<u64>, source: Option<TurnSource>,
) -> bool {
    match source {
        Some(TurnSource::Active) => active == Some(sequence),
        Some(TurnSource::Completed) => completed == Some(sequence) && active != Some(sequence),
        None => active != Some(sequence) && completed != Some(sequence),
    }
}

pub open spec fn publication_turn_kind_rule(kind: &str, turn: bool) -> bool {
    turn == (kind@ == "turn"@)
}

#[verifier::prophetic]
pub open spec fn publication_turn_evidence_rule<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    captured: Option<&'a T>, stored: StoredTurn<'a, T>, sequence: u64, last: i64, equal: F, current: bool,
) -> bool {
    match (captured, stored) {
        (Some(captured), StoredTurn::Turn(stored)) => equal.ensures((captured, stored), current),
        (None, StoredTurn::Absent) => current == (0 <= last < sequence),
        _ => !current,
    }
}

pub open spec fn publication_recovery_refusal_rule(source: SourceFormat, text: &str) -> bool {
    text@ == match source {
        SourceFormat::Legacy => "storage recovery must preserve conversation state and remain non-ready"@,
        SourceFormat::Segmented => "segmented storage recovery must preserve conversation state and remain non-ready"@,
    }
}

}
