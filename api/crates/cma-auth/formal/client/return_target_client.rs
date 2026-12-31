use cma_auth::redirect_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_return_query(path: &str, key: &str) {
    let first = redirect_query_allowed(path, None, false);
    let setup = redirect_query_allowed("/bots/new", Some("setup"), false);
    let duplicate = redirect_query_allowed("/bots/new", Some("setup"), true);
    let other = redirect_query_allowed("/bots/new", Some("tab"), false);
    let wrong_path = redirect_query_allowed("/usage", Some("setup"), false);
    let extra = redirect_query_allowed(path, Some(key), true);
    proof {
        reveal_strlit("/bots/new");
        reveal_strlit("/usage");
        reveal_strlit("setup");
        reveal_strlit("tab");
        assert("/bots/new".spec_bytes().len() == 9) by (compute);
        assert("/usage".spec_bytes().len() == 6) by (compute);
    }
    assert(first && setup && !duplicate && !other && !wrong_path && !extra); // checks redirect_query_rule with return_target_client::check_return_query in return_target::return_query_requires_one_matching_key
}

pub fn check_path_plan(path: &str) {
    let actual = redirect_path_plan(path);
    let root = redirect_path_plan("/");
    let empty = redirect_path_plan("");
    proof {
        reveal_strlit("/");
        reveal_strlit("");
        assert("".spec_bytes().len() == 0) by (compute);
    }
    assert((actual is Components ==> path.spec_bytes().len() <= 256 && path.spec_bytes().len() > 0 && path.spec_bytes()[0] == 47u8) && root is Root && empty is Refuse); // checks redirect_path_plan_rule with return_target_client::check_path_plan in return_target::return_path_distinguishes_root_and_safe_absolute_paths
}

pub fn check_decoded_prefill(text: &str) {
    let actual = decoded_prefill_text_allowed(text);
    let safe = decoded_prefill_text_allowed("é");
    let blank = decoded_prefill_text_allowed(" ");
    let slash = decoded_prefill_text_allowed("a\\b");
    proof {
        reveal_strlit("é");
        reveal_strlit(" ");
        reveal_strlit("a\\b");
        assert("é"@[0] == 'é' && !'é'.is_whitespace());
        assert(" "@[0] == ' ' && ' '.is_whitespace());
        assert("a\\b"@[1] == '\\');
    }
    assert((actual ==> text@.len() <= 512) && safe && !blank && !slash); // checks decoded_prefill_text_rule with return_target_client::check_decoded_prefill in return_target::decoded_prefill_preserves_the_scalar_budget_and_controls
}

pub fn check_task_prefill_tail(raw: &[u8]) {
    let actual = task_prefill_encoded_tail(raw);
    let sent = "/agent-manager?prefill=".as_bytes();
    let wrong = b"";
    let kept = task_prefill_encoded_tail(sent);
    let rejected = task_prefill_encoded_tail(wrong);
    proof {
        assert("/agent-manager?prefill=".spec_bytes().len() == 23) by (compute);
        assert(sent@ == "/agent-manager?prefill=".spec_bytes());
        assert(sent@.take(23) =~= sent@);
        assert(sent@.skip(23) =~= Seq::<u8>::empty());
    }
    assert((actual matches Some(tail) ==> tail@ == raw@.skip(23)) && (kept matches Some(tail) && tail@.len() == 0) && rejected is None); // checks task_prefill_prefix_rule with return_target_client::check_task_prefill_tail in return_target::prefill_prefix_keeps_only_the_original_suffix
}

}
