use super::{Attempt, Command, Source};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — An outcome refers to the exact request when its four identity fields agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_attempt_result(expected, observed, result)))]
pub fn same_attempt(expected: Attempt<'_>, observed: Attempt<'_>) -> bool {
    expected.operation_id == observed.operation_id
        && expected.workspace_id == observed.workspace_id
        && expected.name == observed.name
        && expected.authority_fence == observed.authority_fence
}

// Rule — A snapshot requires a valid commit and honors a commit pin. A public snapshot requires exact commit text; other sources carry no source commit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures source_result(source, recorded, result)))]
pub fn matches_source(source: Source<'_>, recorded: Option<&str>) -> bool {
    match source {
        Source::Snapshot { reference } => {
            let Some(commit) = recorded else {
                return false;
            };
            if !valid_hex(commit, true) {
                return false;
            }
            if let Some(pin) = reference {
                if valid_hex(pin, true) {
                    return same_ascii_case(commit, pin);
                }
            }
            true
        }
        Source::PublicSnapshot { commit } => matches!(recorded, Some(value) if value == commit),
        Source::Other => recorded.is_none(),
    }
}

// Rule — Each expected command has exactly one receipt at its index, successful exit, and two valid digests.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures commands_result(count, commands@, result)))]
pub fn valid_commands(count: usize, commands: &[Command<'_>]) -> bool {
    if count != commands.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= commands.len(), commands.len() == count, commands_prefix(commands@, index as int), decreases commands.len() - index))]
    while index < commands.len() {
        let command = commands[index];
        if command.index as usize != index
            || command.exit_code != 0
            || !valid_hex(command.stdout_sha256, false)
            || !valid_hex(command.stderr_sha256, false)
        {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Commit IDs admit 40 or 64 ASCII hex bytes. Digests admit exactly 64 ASCII hex bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hex_result(text, allow_short, result)))]
pub fn valid_hex(text: &str, allow_short: bool) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 64 && !(allow_short && bytes.len() == 40) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= bytes.len(), bytes@ == text.spec_bytes(), hex_width(bytes.len() as int, allow_short), hex_prefix(bytes@, index as int), decreases bytes.len() - index))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !byte.is_ascii_hexdigit() {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Fold an uppercase ASCII letter to lowercase and retain every other byte.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == folded_ascii(byte)))]
pub fn fold_ascii(byte: u8) -> u8 {
    if (b'A'..=b'Z').contains(&byte) {
        byte + (b'a' - b'A')
    } else {
        byte
    }
}

// Rule — Match byte strings of equal length when all corresponding bytes agree after ASCII case folding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ascii_case_result(left, right, result)))]
pub fn same_ascii_case(left: &str, right: &str) -> bool {
    let a = left.as_bytes();
    let b = right.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= a.len(), a.len() == b.len(), a@ == left.spec_bytes(), b@ == right.spec_bytes(), ascii_prefix(a@, b@, index as int), decreases a.len() - index))]
    while index < a.len() {
        if fold_ascii(a[index]) != fold_ascii(b[index]) {
            return false;
        }
        index += 1;
    }
    true
}
