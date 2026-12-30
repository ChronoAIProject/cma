use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn unsealed_record_rule(history_seal: bool, result: Result<(), ()>) -> bool {
    result == if history_seal { Err(()) } else { Ok(()) }
}

pub open spec fn retirement_identity_rule(identity: RetirementIdentity, result: bool) -> bool {
    let record = (identity.allocation@, identity.sandbox@, identity.created_at@);
    let history = (identity.history_allocation@, identity.history_sandbox@, identity.history_created_at@);
    result == (identity.version == 1 && record == history)
}

pub open spec fn retirement_state_rule(state: RetiredState, result: bool) -> bool {
    let recorded = super::audit::field_text(state.record_retired_at);
    let retired = super::audit::field_text(state.status) == Some("retired"@)
        && recorded == Some(state.receipt_retired_at@) && recorded == Some(state.sealed_at@);
    let inactive = !state.purge_scheduled && !state.runtime_attached && !state.home_attached
        && super::audit::field_text(state.work_step) == Some("none"@) && !state.work_lease_present
        && !state.credential_current && !state.credential_pending && !state.has_revoke_debt;
    result == (retired && inactive)
}

pub open spec fn digest_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn retirement_digest_rule(bytes: Seq<u8>, result: bool) -> bool {
    result == (bytes.len() == 64 && forall |i: int| 0 <= i < bytes.len() ==> digest_byte(#[trigger] bytes[i]))
}

}
