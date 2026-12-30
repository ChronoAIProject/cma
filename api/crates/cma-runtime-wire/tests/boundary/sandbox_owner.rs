use cma_runtime_wire::{
    has_non_whitespace,
    owner_protocol::{valid_sandbox_owner_token, SandboxOwnerToken},
    valid_owner_text,
};

#[test]
fn nonblank_text_uses_unicode_whitespace() {
    assert!(!has_non_whitespace(""));
    assert!(!has_non_whitespace(" \t\u{2003}"));
    assert!(has_non_whitespace(" é "));
    assert!(has_non_whitespace("\u{200b}"));
}

#[test]
fn owner_text_preserves_padding_counts_bytes_and_refuses_controls() {
    for (text, maximum, accepted) in [
        ("", 128, false),
        ("\u{2003}", 128, false),
        ("é", 1, false),
        ("é", 2, true),
        (" é ", 4, true),
        ("name\u{009f}", 128, false),
        ("name\t", 128, false),
    ] {
        assert_eq!(valid_owner_text(text, maximum), accepted);
    }
}

#[test]
fn sandbox_owner_requires_the_current_wire_version_and_each_token_field() {
    let token = SandboxOwnerToken {
        protocol: 1,
        member: "member",
        epoch: 3,
        sandbox: "sandbox",
        generation: 2,
        boot: "boot",
        home: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    };
    assert!(valid_sandbox_owner_token(token));
    for malformed in [
        SandboxOwnerToken {
            protocol: 2,
            ..token
        },
        SandboxOwnerToken { epoch: 0, ..token },
        SandboxOwnerToken {
            generation: 0,
            ..token
        },
        SandboxOwnerToken {
            sandbox: &"é".repeat(129),
            ..token
        },
        SandboxOwnerToken {
            member: &"m".repeat(129),
            ..token
        },
        SandboxOwnerToken {
            boot: "\u{2003}",
            ..token
        },
        SandboxOwnerToken {
            home: "home",
            ..token
        },
    ] {
        assert!(!valid_sandbox_owner_token(malformed));
    }
    assert!(valid_sandbox_owner_token(SandboxOwnerToken {
        sandbox: &"é".repeat(128),
        boot: " boot ",
        ..token
    }));
}
