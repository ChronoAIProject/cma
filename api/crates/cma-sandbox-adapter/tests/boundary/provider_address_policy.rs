use cma_sandbox_adapter::hosted_provider_address_policy::*;

#[test]
fn creator_uses_exact_byte_limit_and_scalars() {
    assert!(provider_creator_allowed("team north"));
    assert!(provider_creator_allowed(&"é".repeat(128)));
    assert!(!provider_creator_allowed(&"é".repeat(129)));
    for value in ["", " team", "team\u{2003}", "team\u{0085}north", "te\0am"] {
        assert!(!provider_creator_allowed(value), "accepted {value:?}");
    }
}

#[test]
fn address_uses_exact_byte_limit_and_scalars() {
    assert!(provider_address_text_allowed("runtime.example/proxy"));
    assert!(provider_address_text_allowed(&"é".repeat(1_024)));
    assert!(!provider_address_text_allowed(&"é".repeat(1_025)));
    for value in ["", "//runtime.example", "runtime.example/a b", "a\u{2003}b", "a\u{0080}b", "a\nb"] {
        assert!(!provider_address_text_allowed(value), "accepted {value:?}");
    }
}
