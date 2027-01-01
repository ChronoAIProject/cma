use cma_sandbox_domain::agent_creation_title::creation_title;

#[test]
fn only_user_names_changed_by_cleanup_get_an_initial_override() {
    for (exact, cleaned) in [
        ("【测试】", "测试"),
        ("(draft)", "draft"),
        ("\"a\"", "a"),
        ("★ a", "a"),
        ("# a", "a"),
    ] {
        assert_eq!(
            creation_title(exact, Some(cleaned), true, true, 0),
            Some((cleaned, Some(exact)))
        );
        assert_eq!(creation_title(exact, Some(cleaned), false, true, 0), None);
        assert_eq!(creation_title(exact, Some(cleaned), true, false, 0), None);
        assert_eq!(creation_title(exact, Some(cleaned), true, true, 1), None);
    }
    for owner_named in [false, true] {
        assert_eq!(
            creation_title("clean", Some("clean"), true, owner_named, 0),
            Some(("clean", None))
        );
        assert_eq!(creation_title("★", None, true, owner_named, 0), None);
        assert_eq!(creation_title("★", Some(""), true, owner_named, 0), None);
        assert_eq!(creation_title("", Some("text"), true, owner_named, 0), None);
    }
}
