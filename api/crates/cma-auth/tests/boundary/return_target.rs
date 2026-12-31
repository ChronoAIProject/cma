use cma_auth::redirect_rules::{decoded_prefill_text_allowed, redirect_path_plan, redirect_query_allowed, RedirectPath};

#[test]
fn return_query_requires_one_matching_key() {
    assert!(redirect_query_allowed("/usage", None, false));
    assert!(redirect_query_allowed("/bots/new", Some("setup"), false));
    assert!(redirect_query_allowed("/sandboxes/sbx_1", Some("tab"), false));
    assert!(!redirect_query_allowed("/bots/new", Some("setup"), true));
    assert!(!redirect_query_allowed("/bots/new", Some("tab"), false));
    assert!(!redirect_query_allowed("/usage", Some("setup"), false));
}

#[test]
fn return_path_distinguishes_root_and_safe_absolute_paths() {
    assert_eq!(redirect_path_plan("/"), RedirectPath::Root);
    assert_eq!(redirect_path_plan("/usage"), RedirectPath::Components);
    assert_eq!(redirect_path_plan("usage"), RedirectPath::Refuse);
    assert_eq!(redirect_path_plan("/%61"), RedirectPath::Refuse);
    assert_eq!(redirect_path_plan(&format!("/{}", "a".repeat(255))), RedirectPath::Components);
    assert_eq!(redirect_path_plan(&format!("/{}", "a".repeat(256))), RedirectPath::Refuse);
}

#[test]
fn decoded_prefill_preserves_the_scalar_budget_and_controls() {
    assert!(decoded_prefill_text_allowed("é"));
    assert!(decoded_prefill_text_allowed(&"é".repeat(512)));
    assert!(!decoded_prefill_text_allowed(&"é".repeat(513)));
    assert!(!decoded_prefill_text_allowed(" \u{2003}"));
    assert!(!decoded_prefill_text_allowed("a\\b"));
    assert!(!decoded_prefill_text_allowed("a\u{202e}b"));
}

#[test]
fn prefill_prefix_keeps_only_the_original_suffix() {
    use cma_auth::redirect_rules::task_prefill_encoded_tail;

    assert_eq!(
        task_prefill_encoded_tail(b"/agent-manager?prefill=a+b"),
        Some(b"a+b".as_slice())
    );
    assert_eq!(task_prefill_encoded_tail(b"/agent-manager?prefill="), Some(b"".as_slice()));
    assert_eq!(task_prefill_encoded_tail(b"/agent-manager?prefill"), None);
}
