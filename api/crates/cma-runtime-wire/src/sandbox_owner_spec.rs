use crate::bounded_text::owner_text_rule;
use crate::runtime_status::home_identity_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn sandbox_owner_token_result(token: SandboxOwnerToken<'_>, valid: bool) -> bool {
    valid <==> {
        &&& token.protocol == OWNER_PROTOCOL_VERSION
        &&& token.epoch > 0 && token.generation > 0
        &&& home_identity_rule(token.home.spec_bytes())
        &&& owner_text_rule(token.member@, 128, true)
        &&& owner_text_rule(token.boot@, 128, true)
        &&& owner_text_rule(token.sandbox@, 256, true)
    }
}

}
