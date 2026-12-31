use vstd::prelude::*;

verus! {

use cma_sandbox_adapter::acp_handshake_settings::{handshake_settings_allowed, handshake_text_allowed};
use vstd::string::StringSliceAdditionalSpecFns;

pub fn check_handshake_text(path: &str, mode: &str) {
    let absolute = handshake_text_allowed(path, true);
    assert(!absolute || path@[0] == '/'); // checks handshake_text_rule with acp_handshake_settings_client::check_handshake_text in acp_handshake_settings::handshake_text_matches_original_path_and_mode_grammar
    let trimmed = handshake_text_allowed(mode, false);
    assert(!trimmed || 1 <= mode.spec_bytes().len() <= 128);
    assert(!trimmed || (!mode@[0].is_whitespace() && !mode@[mode@.len() - 1].is_whitespace()));
    let root = "/";
    let relative = "a";
    proof {
        reveal_strlit("/");
        reveal_strlit("a");
        assert("/"@ =~= seq!['/']);
        assert("a"@ =~= seq!['a']);
        assert("/".spec_bytes().len() == 1) by (compute);
        assert("a".spec_bytes().len() == 1) by (compute);
    }
    let accepted = handshake_text_allowed(root, true);
    let refused = handshake_text_allowed(relative, true);
    assert(accepted && !refused);
}

pub fn check_handshake_settings(cwd: &str, mode: Option<&str>, sequence: u64, refresh: bool, prompt: bool) {
    let allowed = handshake_settings_allowed(cwd, mode, Some(sequence), refresh, prompt);
    assert(!allowed || (sequence > 0 && refresh && !prompt)); // checks handshake_settings_rule with acp_handshake_settings_client::check_handshake_settings in acp_handshake_settings::handshake_settings_checks_recovered_context_before_initialization
    let root = "/";
    proof {
        reveal_strlit("/");
        assert("/"@ =~= seq!['/']);
        assert("/".spec_bytes().len() == 1) by (compute);
    }
    let accepted = handshake_settings_allowed(root, None, Some(1), true, false);
    let refused = handshake_settings_allowed(root, None, Some(1), true, true);
    let ordinary = handshake_settings_allowed(root, None, None, false, true);
    assert(accepted && !refused && ordinary);
}

}
