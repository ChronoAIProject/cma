use cma_sandbox_adapter::recovery_refusal_code::{
    redact as codex_recovery_redacted, PROVIDER_CODES as CODEX_RECOVERY_PROVIDER_CODES,
};
use vstd::prelude::*;

verus! {

pub fn check_codex_recovery_redaction(raw: Option<&str>) {
    let observed = codex_recovery_redacted(raw);
    let ghost exact = match raw {
        Some(original) => observed@ == original@ || observed == "unknown_code",
        None => observed == "missing_or_invalid_code",
    };
    assert(exact); // checks codex_recovery_redaction_rule with codex_recovery_redaction::check_codex_recovery_redaction in codex_recovery_refusals_keep_only_the_fixed_labels

    let known = codex_recovery_redacted(Some("binary_changed"));
    let missing = codex_recovery_redacted(None);
    proof {
        reveal_strlit("binary_changed");
        assert(CODEX_RECOVERY_PROVIDER_CODES@[0]@ == "binary_changed"@);
        assert(exists |i: int| 0 <= i < CODEX_RECOVERY_PROVIDER_CODES@.len()
            && (#[trigger] CODEX_RECOVERY_PROVIDER_CODES@[i])@ == "binary_changed"@) by {
                assert(CODEX_RECOVERY_PROVIDER_CODES@[0]@ == "binary_changed"@);
            };
    }
    assert(known@ == "binary_changed"@ && missing == "missing_or_invalid_code");
}

}
