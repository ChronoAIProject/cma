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

    pub open spec fn legacy_target_result_rule(target: LegacySessionTarget<'_>, accepted: bool) -> bool {
        accepted == legacy_target_rule(target)
    }

    #[verifier::prophetic]
    pub open spec fn legacy_timed_target_rule<F: FnOnce() -> Option<u64>>(
        target: LegacySessionTarget<'_>, time: F, accepted: bool,
    ) -> bool {
        &&& !legacy_target_rule(target) ==> !accepted
        &&& legacy_target_rule(target) ==> exists |observed: Option<u64>| #[trigger] time.ensures((), observed)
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
}
