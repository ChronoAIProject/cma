// Transport parsing belongs to the interface and adapter. Retained authority
// still requires one bounded, nonempty destination without control characters.
// formal: open — Prove the exact 4096-byte bound and absence of whitespace and control scalars.
pub fn valid_tool_endpoint(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 4096
        && !value.chars().any(char::is_whitespace)
        && !value.chars().any(char::is_control)
}
