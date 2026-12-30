use cma_types::nonblank;
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("service_admission_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(
        tag = "mode",
        content = "value",
        rename_all = "snake_case",
        deny_unknown_fields
    )
)]
pub enum SandboxAdmissionName {
    Exact(String),
    Allocate(String),
}

impl SandboxAdmissionName {
    // formal: no decision — Borrow the original exact name or allocation base.
    pub fn value(&self) -> &str {
        match self {
            Self::Exact(value) | Self::Allocate(value) => value,
        }
    }
}

/// An explicit Sandbox name failed the original admission checks.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidSandboxName;

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_SANDBOX_NAME_BYTES: usize = 64;

/// An explicit name preserves the original text when valid.
#[allow(
    clippy::needless_as_bytes,
    reason = "Use the UTF-8 byte length in the proof"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures explicit_sandbox_name_rule(name, valid)))]
pub fn valid_explicit_name(name: &str) -> bool {
    nonblank(name)
        && name.as_bytes().len() <= MAX_SANDBOX_NAME_BYTES
        && !name.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == (scalar == '\0')))]
            |scalar: char| scalar == '\0',
        )
}

/// Return the longest prefix whose complete Unicode scalars fit the byte cap.
#[cfg_attr(verus_keep_ghost, verus_spec(prefix => ensures sandbox_name_prefix_rule(value@, limit, prefix@)))]
pub fn sandbox_name_prefix(value: &str, limit: usize) -> String {
    let mut chars = value.chars();
    let mut prefix = String::new();
    let mut bytes = 0usize;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost mut count = 0int; }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 0 <= count <= value@.len(),
            chars.remaining() == value@.skip(count),
            prefix@ == value@.take(count),
            bytes == encode_utf8(prefix@).len(),
            bytes <= limit,
        decreases chars.remaining().len(),
    ))]
    loop {
        let Some(character) = chars.next() else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(count == value@.len());
            }
            return prefix;
        };
        let width = character.len_utf8();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(count < value@.len());
            assert(character == value@[count]);
        }
        if width > limit - bytes {
            return prefix;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            encode_utf8_push(prefix@, character);
        }
        prefix.push(character);
        bytes += width;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            count = count + 1;
            assert(chars.remaining() =~= value@.skip(count));
            assert(prefix@ =~= value@.take(count));
        }
    }
}

// Remove edge whitespace before applying the cap, without copying the full name.
#[allow(
    clippy::needless_as_bytes,
    reason = "Use the UTF-8 byte length in the proof"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_name_trim_rule(value, result)))]
#[allow(
    clippy::while_let_loop,
    reason = "Prove the empty-iterator exit after recording the original remainder"
)]
pub fn trim_profile_name(value: &str) -> &str {
    let mut chars = value.chars();
    let mut start_byte = 0usize;
    let total = value.as_bytes().len();
    let mut end_byte = total;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost mut start = 0int; }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant_except_break 0 <= start <= value@.len(),
            chars.remaining() == value@.skip(start),
            profile_space_run(value@, 0, start),
            start_byte == encode_utf8(value@.take(start)).len(),
            total == value.spec_bytes().len(),
        ensures 0 <= start < value@.len(),
            profile_space_run(value@, 0, start),
            !value@[start].is_whitespace(),
            chars.remaining() == value@.skip(start + 1),
            start_byte == encode_utf8(value@.take(start)).len(),
        decreases chars.remaining().len()
    ))]
    loop {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost before = chars.remaining(); }
        let Some(scalar) = chars.next() else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                reveal_strlit("");
                assert(start == value@.len());
                assert(value@.subrange(start, start) =~= ""@);
                assert(profile_name_trim_at(value, "", start, start));
            }
            return "";
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(start < value@.len() && scalar == value@[start]);
            assert(before.drop_first() =~= value@.skip(start + 1));
        }
        if !scalar.is_whitespace() {
            break;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(value@.take(start).push(scalar) =~= value@.take(start + 1));
            encode_utf8_push(value@.take(start), scalar);
            encode_utf8_concat(value@.take(start + 1), value@.skip(start + 1));
            assert(value@.take(start + 1) + value@.skip(start + 1) =~= value@);
            assert(encode_utf8(value@.take(start + 1)).len() <= total);
            assert(start_byte + encode_scalar(scalar as u32).len() <= total);
        }
        start_byte += scalar.len_utf8();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { start = start + 1; }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost mut end = value@.len() as int; }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(value@.take(end) =~= value@);
        assert(end_byte == encode_utf8(value@.take(end)).len());
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant_except_break 0 <= start < end <= value@.len(),
            !value@[start].is_whitespace(),
            profile_space_run(value@, 0, start),
            profile_space_run(value@, end, value@.len() as int),
            chars.remaining() == value@.subrange(start + 1, end),
            start_byte == encode_utf8(value@.take(start)).len(),
            end_byte == encode_utf8(value@.take(end)).len(),
        ensures 0 <= start < end <= value@.len(),
            !value@[start].is_whitespace(),
            !value@[end - 1].is_whitespace(),
            profile_space_run(value@, 0, start),
            profile_space_run(value@, end, value@.len() as int),
            start_byte == encode_utf8(value@.take(start)).len(),
            end_byte == encode_utf8(value@.take(end)).len(),
        decreases chars.remaining().len()
    ))]
    loop {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost before = chars.remaining(); }
        let Some(scalar) = chars.next_back() else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(end == start + 1); }
            break;
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(start + 1 < end);
            assert(scalar == value@[end - 1]);
            assert(before.drop_last() =~= value@.subrange(start + 1, end - 1));
        }
        if !scalar.is_whitespace() {
            break;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(value@.take(end - 1).push(scalar) =~= value@.take(end));
            encode_utf8_push(value@.take(end - 1), scalar);
        }
        end_byte -= scalar.len_utf8();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { end = end - 1; }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn profile_encoded_split(chars: Seq<char>, index: int)
            requires 0 <= index <= chars.len(),
            ensures
                is_char_boundary(encode_utf8(chars), encode_utf8(chars.take(index)).len() as int),
                encode_utf8(chars).take(encode_utf8(chars.take(index)).len() as int) == encode_utf8(chars.take(index)),
                encode_utf8(chars).skip(encode_utf8(chars.take(index)).len() as int) == encode_utf8(chars.skip(index)),
            decreases index,
        {
            let prefix = chars.take(index);
            let suffix = chars.skip(index);
            assert(prefix + suffix =~= chars);
            encode_utf8_concat(prefix, suffix);
            encode_utf8_valid_utf8(chars);
            if index == 0 {
                assert(prefix =~= Seq::<char>::empty());
                reveal(is_char_boundary);
            } else {
                encode_utf8_first_scalar(chars);
                encode_utf8_first_scalar(prefix);
                let remaining = chars.drop_first();
                assert(prefix.drop_first() =~= remaining.take(index - 1));
                assert(pop_first_scalar(encode_utf8(chars)) =~= encode_utf8(remaining));
                profile_encoded_split(remaining, index - 1);
                reveal_with_fuel(encode_utf8, 2);
                assert(encode_utf8(prefix).len() == length_of_first_scalar(encode_utf8(chars))
                    + encode_utf8(remaining.take(index - 1)).len());
                reveal_with_fuel(is_char_boundary, 2);
            }
        }
        profile_encoded_split(value@, start);
        profile_encoded_split(value@, end);
        let before = value@.take(start);
        let retained = value@.subrange(start, end);
        assert(before + retained =~= value@.take(end));
        encode_utf8_concat(before, retained);
        lemma_encode_utf8_len_strictly_monotonic(value@, start, end);
        assert(start_byte < end_byte);
        if end < value@.len() {
            lemma_encode_utf8_len_strictly_monotonic(value@, end, value@.len() as int);
        }
        assert(value@.take(value@.len() as int) =~= value@);
        assert(end_byte <= value.spec_bytes().len());
        encode_utf8_valid_utf8(value@);
        lemma_is_char_boundary_prefix(value.spec_bytes(), start_byte as int, end_byte as int);
        let bytes = value.spec_bytes();
        let retained_bytes = encode_utf8(retained);
        let before_bytes = encode_utf8(before);
        let joined = before_bytes + retained_bytes;
        assert(bytes.take(end_byte as int) =~= joined);
        assert(before_bytes.len() == start_byte);
        assert(joined.len() == end_byte);
        let window = bytes.subrange(start_byte as int, end_byte as int);
        assert(window.len() == retained_bytes.len());
        assert forall |i: int| 0 <= i < window.len() implies window[i] == retained_bytes[i] by {
            assert(window[i] == bytes[start_byte + i]);
            assert(joined[start_byte + i] == bytes.take(end_byte as int)[start_byte + i]);
            assert(bytes.take(end_byte as int)[start_byte + i] == bytes[start_byte + i]);
            assert(joined[start_byte + i] == retained_bytes[i]);
        }
        assert(window =~= retained_bytes);
    }
    let (prefix, _) = value.split_at(end_byte);
    let (_, trimmed) = prefix.split_at(start_byte);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(trimmed.spec_bytes() =~= encode_utf8(value@.subrange(start, end)));
        encode_utf8_decode_utf8(trimmed@);
        encode_utf8_decode_utf8(value@.subrange(start, end));
        assert(profile_name_trim_at(value, trimmed, start, end));
    }
    trimmed
}

/// Return the original explicit name whenever the exact validation accepts it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures explicit_name_result(name@, result)))]
pub fn exact_name(name: String) -> Result<String, InvalidSandboxName> {
    if valid_explicit_name(name.as_str()) {
        Ok(name)
    } else {
        Err(InvalidSandboxName)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures derived_sandbox_name_rule(profile_name, result)))]
pub fn derived_name(profile_name: &str) -> String {
    let trimmed = trim_profile_name(profile_name);
    sandbox_name_prefix(trimmed, MAX_SANDBOX_NAME_BYTES)
}

/// An explicit request takes precedence, including its validation refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures requested_sandbox_name_rule(name, profile_name, result)))]
pub fn requested_name(
    name: Option<String>,
    profile_name: &str,
) -> Result<SandboxAdmissionName, InvalidSandboxName> {
    match name {
        Some(name) => match exact_name(name) {
            Ok(name) => Ok(SandboxAdmissionName::Exact(name)),
            Err(error) => Err(error),
        },
        None => Ok(SandboxAdmissionName::Allocate(derived_name(profile_name))),
    }
}

/// Append the canonical decimal text of the original retry number.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures decimal_suffix_rule(prefix@, number, result),
    decreases number,
))]
pub fn append_allocation_decimal(mut prefix: String, number: u64) -> String {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost original = prefix@; }
    if number >= 10 {
        prefix = append_allocation_decimal(prefix, number / 10);
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let digit = (b'0' + (number % 10) as u8) as u8 as char;
        reveal_with_fuel(allocation_decimal_digits, 2);
        if number >= 10 {
            let higher = allocation_decimal_digits(number / 10);
            assert(prefix@ == original + higher);
            assert(allocation_decimal_digits(number) == higher.push(digit));
        } else {
            assert(prefix@ == original);
            assert(allocation_decimal_digits(number) =~= seq![digit]);
        }
        assert(prefix@.push(digit) =~= original + allocation_decimal_digits(number));
    }
    prefix.push((b'0' + (number % 10) as u8) as char);
    prefix
}

/// Allocate the numbered Sandbox name with its exact UTF-8 byte budget.
#[allow(
    clippy::needless_as_bytes,
    reason = "Use the UTF-8 byte length in the proof"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocated_sandbox_name_rule(base, number, result)))]
pub fn allocated_sandbox_name(base: &str, number: u64) -> Option<String> {
    if number == 0 || !valid_explicit_name(base) {
        return None;
    }
    if number == 1 {
        return Some(base.to_owned());
    }
    let suffix = append_allocation_decimal("-".to_owned(), number);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn decimal_bytes_fit(number: u64, width: nat)
            requires width > 0, number < pow(10, width),
            ensures encode_utf8(allocation_decimal_digits(number)).len() <= width,
            decreases number,
        {
            let digit = (b'0' + (number % 10) as u8) as u8 as char;
            assert('0' <= digit <= '9');
            assert(encode_scalar(digit as u32).len() == 1);
            if number < 10 {
                encode_utf8_push(Seq::<char>::empty(), digit);
                assert(allocation_decimal_digits(number) =~= Seq::<char>::empty().push(digit));
            } else {
                lemma_pow0(10);
                lemma_pow1(10);
                assert(width > 1);
                lemma_pow_division_inequality(number as nat, 10, width, 1);
                decimal_bytes_fit(number / 10, (width - 1) as nat);
                encode_utf8_push(allocation_decimal_digits(number / 10), digit);
                assert(allocation_decimal_digits(number) =~= allocation_decimal_digits(number / 10).push(digit));
            }
        }

        reveal_with_fuel(pow, 22);
        assert(pow(10, 20) == 100_000_000_000_000_000_000int) by (compute_only);
        decimal_bytes_fit(number, 20);
        reveal_strlit("-");
        assert("-"@ =~= seq!['-']);
        encode_utf8_push(Seq::<char>::empty(), '-');
        encode_utf8_concat(seq!['-'], allocation_decimal_digits(number));
        assert(encode_utf8(suffix@).len() <= 21);
    }
    let suffix_text = suffix.as_str();
    let suffix_bytes = suffix_text.as_bytes().len();
    let limit = MAX_SANDBOX_NAME_BYTES - suffix_bytes;
    let mut name = sandbox_name_prefix(base, limit);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost prefix = name@; }
    name.push_str(suffix_text);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(sandbox_name_prefix_rule(base@, limit, prefix));
        assert(name@ == prefix + suffix@);
        assert(name@.take(prefix.len() as int) =~= prefix);
        encode_utf8_concat(prefix, suffix@);
    }
    Some(name)
}
