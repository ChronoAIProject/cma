use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub open spec fn legacy_identity_text(text: Seq<char>) -> bool {
        exists|i: int| 0 <= i < text.len() && !(#[trigger] text[i]).is_whitespace()
    }

    pub open spec fn legacy_target_rule(target: LegacySessionTarget<'_>) -> bool {
        match target {
            LegacySessionTarget::Sandbox(sandbox) => legacy_identity_text(sandbox@),
            LegacySessionTarget::Lease { sandbox, session } => {
                &&& legacy_identity_text(sandbox@)
                &&& legacy_identity_text(session@)
                &&& session.spec_bytes().len() <= 128
            },
        }
    }

    /// The time is read only for a valid target. It then has one answer.
    #[verifier::prophetic]
    pub open spec fn timed_target_answers<T, F: FnOnce() -> Option<T>>(target: LegacySessionTarget<'_>, time: F) -> bool {
        legacy_target_rule(target) ==> crate::rules::answers_one_result(time)
    }

    #[verifier::prophetic]
    pub open spec fn legacy_timed_target_rule<T, F: FnOnce() -> Option<T>>(
        target: LegacySessionTarget<'_>, time: F, accepted: bool,
    ) -> bool {
        &&& !legacy_target_rule(target) ==> !accepted
        &&& legacy_target_rule(target) ==>
            exists |observed: Option<T>| #[trigger] time.ensures((), observed)
                && accepted == (observed is Some)
    }

    pub open spec fn legacy_session_write_rule(
        write: LegacySessionWrite, count: u64, result: Result<bool, LegacyWriteRefusal>,
    ) -> bool {
        match write {
            LegacySessionWrite::Renew => {
                &&& (result == Ok(true)) == (count == 1)
                &&& (result == Err(LegacyWriteRefusal::MissingSession)) == (count != 1)
            },
            LegacySessionWrite::Close => result == Ok(count == 1),
            LegacySessionWrite::ParentFence => {
                &&& (result == Ok(false)) == (count == 1)
                &&& (result == Err(LegacyWriteRefusal::ParentConflict)) == (count != 1)
            },
        }
    }

    pub open spec fn legacy_field_count_rule(count: usize, accepted: bool) -> bool {
        accepted == (count as int == 3)
    }

    pub open spec fn legacy_refusal_answer_rule<E>(
        refusal: LegacyWriteRefusal, answers: LegacyRefusalAnswers<E>, answer: E,
    ) -> bool {
        match refusal {
            LegacyWriteRefusal::MissingSession => answer == answers.not_found,
            LegacyWriteRefusal::ParentConflict => answer == answers.conflict,
        }
    }
}
