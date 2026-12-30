use cma_runtime_wire::agent_filesystem::{valid_identity, valid_path, AgentFileRenameRequest};

#[test]
fn file_identity_uses_utf8_bytes_and_exact_character_classes() {
    let boot = "0123456789abcdefABCDEF0123456789";
    let at_limit = "🦀".repeat(64);
    let over_limit = format!("{at_limit}a");
    let cases = [
        ("s", 1, boot, true),
        ("s", u64::MAX, boot, true),
        ("s", 0, boot, false),
        ("", 1, boot, false),
        (" ", 1, boot, true),
        (" .\u{a0}\u{200b}名 ", 1, boot, true),
        ("s\0", 1, boot, false),
        ("s\t", 1, boot, false),
        ("\ts", 1, boot, false),
        ("s\u{1f}", 1, boot, false),
        ("s~", 1, boot, true),
        ("s\u{7f}", 1, boot, false),
        ("s\u{80}", 1, boot, false),
        ("s\u{85}", 1, boot, false),
        ("s\u{9f}", 1, boot, false),
        (at_limit.as_str(), 1, boot, true),
        (over_limit.as_str(), 1, boot, false),
        ("s", 1, "", false),
        ("s", 1, &boot[..31], false),
        ("s", 1, "0123456789abcdefABCDEF01234567890", false),
        ("s", 1, "0123456789abcdefABCDEF012345678G", false),
        ("s", 1, "0123456789abcdefABCDEF012345678:", false),
        ("s", 1, "0123456789abcdefABCDEF012345678/", false),
        ("s", 1, "0123456789abcdefABCDEF012345678@", false),
        ("s", 1, "0123456789abcdefABCDEF012345678`", false),
        ("s", 1, "0123456789abcdefABCDEF012345678g", false),
        ("s", 1, "0123456789abcdefABCDEF01234567é", false),
    ];
    for (sandbox, generation, boot, expected) in cases {
        assert_eq!(
            valid_identity(sandbox, generation, boot),
            expected,
            "sandbox {sandbox:?}, generation {generation}, boot {boot:?}"
        );
    }
}

#[test]
fn file_path_preserves_platform_components_and_raw_utf8_limit() {
    let at_limit = "🦀".repeat(256);
    let over_limit = format!("{at_limit}a");
    let cases = [
        ("", true),
        (".hidden/文件.txt", true),
        ("directory//file", true),
        ("directory/./file", true),
        ("directory/file/.", true),
        ("directory/file/", true),
        ("directory/..hidden", true),
        ("directory/\u{0085}", true),
        (" ", true),
        (" ./dir", true),
        ("dir/C:leaf", true),
        ("ab:leaf", true),
        (".", false),
        ("./dir", false),
        ("..", false),
        ("../file", false),
        ("directory/../file", false),
        ("directory/..", false),
        ("/file", false),
        ("//directory/file", false),
        ("directory\\file", false),
        ("directory/leaf\0", false),
        ("C:leaf", !cfg!(windows)),
        ("C:/leaf", !cfg!(windows)),
        (at_limit.as_str(), true),
        (over_limit.as_str(), false),
    ];
    for (path, expected) in cases {
        assert_eq!(valid_path(path), expected, "path {path:?}");
    }
}

#[test]
fn file_rename_requires_distinct_siblings_and_valid_destination_leaf() {
    let leaf_at_limit = format!("{}a", "é".repeat(127));
    let leaf_over_limit = "é".repeat(128);
    let padded_leaf_at_limit = format!(" {} ", "x".repeat(253));
    let padded_leaf_over_limit = format!(" {padded_leaf_at_limit}");
    let parent = "a".repeat(768);
    let source_at_limit = format!("{parent}/{leaf_at_limit}");
    let source_over_limit = format!("{parent}/{leaf_over_limit}");
    let sibling = format!("{parent}/x");
    let long_parent = format!("{parent}b");
    let short_under_long_parent = format!("{long_parent}/x");
    let destination_over_limit = format!("{long_parent}/{leaf_at_limit}");

    let cases = [
        ("old", "new", true),
        ("dir/.old", "dir/.new", true),
        ("dir/.old", "dir/..new", true),
        ("dir/sub/old", "dir/sub/new", true),
        ("a/b/c", "a/d", false),
        ("a/b/c", "a/b/\u{2003}\u{a0}", false),
        ("dir/old", "dir/ new ", true),
        ("dir/old", "dir/\u{2003}new\u{a0}", true),
        ("dir/old", "dir/\u{200b}", true),
        ("dir/old", "dir/\u{a0}x", true),
        ("dir/old", "dir/~", true),
        ("dir/ ", "dir/new", true),
        ("dir/old\u{0085}", "dir/new", true),
        ("dir\u{0085}/old", "dir\u{0085}/new", true),
        ("dir/old", "dir/OLD", true),
        ("dir/é", "dir/e\u{301}", true),
        ("C:old", "C:new", !cfg!(windows)),
        ("C:old", "new", !cfg!(windows)),
        ("old", "C:new", !cfg!(windows)),
        ("", "new", false),
        ("old", "", false),
        ("dir/old", "dir/old", false),
        ("dir/old", "Dir/new", false),
        ("dir/old", "other/new", false),
        ("dir/old", "dir/sub/new", false),
        ("left/common/old", "right/common/new", false),
        ("old", "dir/new", false),
        ("dir//old", "dir//new", false),
        ("dir/./old", "dir/./new", false),
        ("dir/", "dir/new", false),
        ("dir/.", "dir/new", false),
        ("dir/old", "dir/new/", false),
        ("dir/old", "dir/", false),
        ("dir/old", "dir/.", false),
        ("dir/../old", "dir/../new", false),
        ("dir\\old", "new", false),
        ("old", "new\\leaf", false),
        ("old\0", "new", false),
        ("old", "new\0", false),
        ("old", " ", false),
        ("old", "\u{2003}\u{a0}", false),
        ("old", "new\t", false),
        ("old", "\tnew", false),
        ("old", "\u{1f}new", false),
        ("old", "new\u{7f}", false),
        ("old", "new\u{9f}", false),
        ("old", leaf_at_limit.as_str(), true),
        ("old", leaf_over_limit.as_str(), false),
        ("old", padded_leaf_at_limit.as_str(), true),
        ("old", padded_leaf_over_limit.as_str(), false),
        (leaf_over_limit.as_str(), "new", true),
        (source_at_limit.as_str(), sibling.as_str(), true),
        (source_over_limit.as_str(), sibling.as_str(), false),
        (sibling.as_str(), source_at_limit.as_str(), true),
        (
            short_under_long_parent.as_str(),
            destination_over_limit.as_str(),
            false,
        ),
    ];
    for (path, new_path, expected) in cases {
        let request = AgentFileRenameRequest {
            owner_access: false,
            protected_paths: vec!["fixture".into()],
            sandbox_id: String::new(),
            runtime_generation: 0,
            boot_id: String::new(),
            path: path.into(),
            new_path: new_path.into(),
        };
        assert_eq!(
            request.valid_paths(),
            expected,
            "rename {path:?} to {new_path:?}"
        );
    }

    for owner_access in [false, true] {
        for protected_paths in [vec![], vec!["dir/old".into(), "dir/new".into()]] {
            let mut request = AgentFileRenameRequest {
                owner_access,
                protected_paths,
                sandbox_id: "s".into(),
                runtime_generation: 1,
                boot_id: "a".repeat(32),
                path: "dir/old".into(),
                new_path: "dir/new".into(),
            };
            assert!(request.valid_paths());
            request.new_path = "other/new".into();
            assert!(!request.valid_paths());
        }
    }
}
