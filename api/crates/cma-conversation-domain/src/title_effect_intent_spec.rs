use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn title_effect_agent_rule(agent: &str, valid: bool) -> bool {
    valid <==> 0 < agent.spec_bytes().len() <= 256
}

pub open spec fn title_holder_rule(holder: &str, valid: bool) -> bool {
    valid <==> holder.spec_bytes().len() <= 256
        && exists |i: int| 0 <= i < holder@.len() && !(#[trigger] holder@[i]).is_whitespace()
}

pub open spec fn title_effect_fields_rule(fields: TitleEffectFields, claim_ms: u64, valid: bool) -> bool {
    valid <==> {
        &&& title_holder_rule(fields.holder, true)
        &&& 0 < fields.claim_token.spec_bytes().len() <= 256
        &&& 0 < fields.strategy.spec_bytes().len() <= 128
        &&& 0 < fields.turn_sequence <= i64::MAX
        &&& fields.expires_ms <= i64::MAX
        &&& fields.acquired_ms as int + claim_ms as int == fields.expires_ms
        &&& fields.digests_valid
    }
}

}
