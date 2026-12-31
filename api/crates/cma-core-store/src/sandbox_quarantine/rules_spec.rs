verus! {
    pub open spec fn first_look_rule<S>(marked: bool, sandbox: Option<S>, look: FirstLook<S>) -> bool {
        match look {
            FirstLook::Held => marked,
            FirstLook::Healthy(read) => !marked && sandbox == Some(read),
            FirstLook::Damaged => !marked && sandbox is None,
        }
    }

    pub open spec fn recheck_rule<S>(row: Option<CurrentRow<S>>, checked: Checked<S>) -> bool {
        match row {
            None => checked == Checked::Kept(Kept::<S>::Gone),
            Some(row) => match checked {
                Checked::Kept(Kept::Gone) => false,
                Checked::Kept(Kept::Unknown) => !row.known,
                Checked::Kept(Kept::Healthy(sandbox)) => row.known && row.healthy == Some(sandbox),
                Checked::Kept(Kept::Claimed) => row.known && row.healthy is None && row.claimed,
                Checked::Damaged => row.known && row.healthy is None && !row.claimed,
            },
        }
    }

    pub open spec fn marks_one_row_rule(matched: u64, commit: bool) -> bool {
        commit <==> matched == 1
    }

    pub open spec fn refusal_text(stage: QuarantineStage) -> Seq<char> {
        match stage {
            QuarantineStage::Session => "cannot start retained Sandbox quarantine session"@,
            QuarantineStage::Begin => "cannot start retained Sandbox quarantine transaction"@,
            QuarantineStage::Recheck => "cannot recheck retained Sandbox before quarantine"@,
            QuarantineStage::Write => "cannot quarantine retained Sandbox"@,
        }
    }

    pub open spec fn quarantine_step_rule<S, E>(end: QuarantineEnd<S, E>, step: QuarantineStep<S, E>) -> bool {
        match end {
            QuarantineEnd::Kept(kept) => step == QuarantineStep::<S, E>::Kept(kept),
            QuarantineEnd::Unmatched => step is Again,
            QuarantineEnd::Failed { stage, transient, error } => match step {
                QuarantineStep::Again => transient && !(stage is Session),
                QuarantineStep::Refused { text, can_be_stored, error: reported } => {
                    &&& !transient || stage is Session
                    &&& can_be_stored == (stage is Write)
                    &&& text@ == refusal_text(stage) && reported == error
                },
                _ => false,
            },
            QuarantineEnd::Sent(resolution) => match step {
                QuarantineStep::Marked => resolution is Committed,
                QuarantineStep::Again => resolution is Retry || resolution is Unknown,
                QuarantineStep::Refused { text, can_be_stored, error } => {
                    &&& resolution == CommitResolution::Failed(error)
                    &&& can_be_stored && text@ == "cannot commit retained Sandbox quarantine"@
                },
                QuarantineStep::Kept(_) => false,
            },
        }
    }
}
