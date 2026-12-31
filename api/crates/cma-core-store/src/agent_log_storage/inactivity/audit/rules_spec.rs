use vstd::string::StringSliceAdditionalSpecFns;

verus! {

#[verifier::prophetic]
pub open spec fn log_audit_resume_rule<E, F: FnOnce() -> Result<bool, E>>(
    stored: (u64, u64), current: (u64, u64), same_proof: F, resumed: Result<bool, E>,
) -> bool {
    if stored == current { same_proof.ensures((), resumed) } else { resumed == Ok::<bool, E>(false) }
}

pub open spec fn log_audit_activity_rule<P>(stored: Option<(P, AuditState)>, answer: ActivityProof<P>) -> bool {
    match answer {
        ActivityProof::Missing => stored is None,
        ActivityProof::Preparing => stored matches Some((_, state)) && state is Pending,
        ActivityProof::ByteLimit => stored matches Some((_, state)) && state is ByteLimit,
        ActivityProof::Read(progress) => stored == Some((progress, AuditState::Certified)),
    }
}

pub open spec fn log_audit_head_rule(head: u64, maximum: u64, permitted: bool) -> bool {
    permitted == (1 <= head <= maximum)
}

pub open spec fn log_audit_step_rule<P>(stored: Option<(P, AuditState)>, step: AuditStep<P>) -> bool {
    match step {
        AuditStep::Start => stored is None,
        AuditStep::Resume(progress) => stored == Some((progress, AuditState::Pending)),
        AuditStep::Finished(progress) => stored matches Some((found, state)) && found == progress && !(state is Pending),
    }
}

pub open spec fn log_audit_proof_read_rule(tail_size: Option<usize>, budget: usize, read: bool) -> bool {
    read == (tail_size matches Some(size) ==> size <= budget)
}

pub open spec fn log_audit_position_rule(sequence: u64, row: Option<u64>) -> bool {
    row == if sequence == 0 { None } else { Some(sequence) }
}

pub open spec fn log_audit_size_row_rule(previous: u64, observed: Option<u64>, next: Option<u64>) -> bool {
    match next {
        Some(row) => row == previous + 1 && observed == Some(row),
        None => !(observed matches Some(row) && row == previous + 1),
    }
}

pub open spec fn measured_bytes(sizes: Seq<usize>) -> int
    decreases sizes.len(),
{
    if sizes.len() == 0 { 0 } else { measured_bytes(sizes.drop_last()) + sizes.last() }
}

pub open spec fn log_audit_page_rule(sizes: Seq<usize>, budget: usize, page: AuditPage) -> bool {
    match page {
        AuditPage::TooLarge => sizes.len() > 0 && sizes[0] > budget,
        AuditPage::Rows(rows) => rows <= sizes.len() && (sizes.len() > 0 ==> rows > 0)
            && measured_bytes(sizes.take(rows as int)) <= budget
            && (rows < sizes.len() ==> measured_bytes(sizes.take(rows as int)) + sizes[rows as int] > budget),
    }
}

pub open spec fn log_audit_interval_rule(through: u64, rows: u64, interval: Option<(u64, u64)>) -> bool {
    match interval {
        Some((first, last)) => rows > 0 && first == through + 1 && last == through + rows,
        None => rows == 0 || through + rows > u64::MAX,
    }
}

pub open spec fn log_audit_finish_rule(through: u64, head: u64, finished: bool) -> bool {
    finished == (through == head)
}

pub open spec fn log_audit_save_rule(matched: u64, saved: bool) -> bool {
    saved == (matched == 1)
}

pub open spec fn log_audit_allowance_rule(allowance: usize, size: usize, left: Option<usize>) -> bool {
    match left {
        Some(left) => left == allowance - size,
        None => size > allowance,
    }
}

#[verifier::prophetic]
pub open spec fn log_audit_measured_rule<'a, D, F: Fn(&'a D, &'a D) -> bool>(
    size: usize, measured: usize, digests: Option<(&'a D, &'a D)>, equal: F, same: bool,
) -> bool {
    if size != measured {
        !same
    } else {
        match digests {
            Some((stored, expected)) => equal.ensures((stored, expected), same),
            None => same,
        }
    }
}

pub open spec fn log_audit_row_rule(owner: &str, agent: &str, sequence: u64, expected: u64, audited: bool) -> bool {
    audited == (owner@ == agent@ && sequence == expected)
}

}
