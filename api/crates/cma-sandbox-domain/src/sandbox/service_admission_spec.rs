use vstd::arithmetic::power::{lemma_pow0, lemma_pow1, lemma_pow_division_inequality, pow};
use vstd::string::StringSliceAdditionalSpecFns;

use vstd::std_specs::iter::IteratorSpec;
use vstd::utf8::{
    encode_scalar, encode_utf8, encode_utf8_concat, encode_utf8_decode_utf8,
    encode_utf8_first_scalar, encode_utf8_push, encode_utf8_valid_utf8, is_char_boundary,
    lemma_encode_utf8_len_strictly_monotonic, lemma_is_char_boundary_prefix,
    length_of_first_scalar, pop_first_scalar,
};

verus! {

pub open spec fn explicit_sandbox_name_rule(name: &str, valid: bool) -> bool {
    let nonblank = exists |i: int| 0 <= i < name@.len()
        && !(#[trigger] name@[i]).is_whitespace();
    let has_nul = exists |i: int| 0 <= i < name@.len() && #[trigger] name@[i] == '\0';
    valid == (name.spec_bytes().len() <= 64 && nonblank && !has_nul)
}


pub open spec fn sandbox_name_prefix_rule(value: Seq<char>, limit: usize, prefix: Seq<char>) -> bool {
    let count = prefix.len() as int;
    let size = encode_utf8(prefix).len();
    &&& prefix == value.take(count)
    &&& count <= value.len()
    &&& size <= limit
    &&& count < value.len() ==> size + encode_scalar(value[count] as u32).len() > limit
}


pub open spec fn profile_space_run(value: Seq<char>, start: int, end: int) -> bool {
    forall |i: int| start <= i < end ==> (#[trigger] value[i]).is_whitespace()
}

pub open spec fn profile_name_trim_at(value: &str, result: &str, start: int, end: int) -> bool {
    0 <= start <= end <= value@.len()
        && profile_space_run(value@, 0, start)
        && profile_space_run(value@, end, value@.len() as int)
        && result@ == value@.subrange(start, end)
}

pub open spec fn profile_name_trim_rule(value: &str, result: &str) -> bool {
    exists |start: int, end: int| #[trigger] profile_name_trim_at(value, result, start, end)
        && (start == end || (!value@[start].is_whitespace() && !value@[end - 1].is_whitespace()))
}

pub open spec fn admissible_name_text(name: Seq<char>) -> bool {
    &&& encode_utf8(name).len() <= 64
    &&& exists |i: int| 0 <= i < name.len() && !(#[trigger] name[i]).is_whitespace()
    &&& forall |i: int| 0 <= i < name.len() ==> #[trigger] name[i] != '\0'
}

pub open spec fn explicit_name_result(name: Seq<char>, result: Result<String, InvalidSandboxName>) -> bool {
    match result {
        Ok(accepted) => admissible_name_text(name) && accepted@ == name,
        Err(_) => !admissible_name_text(name),
    }
}

pub open spec fn derived_sandbox_name_rule(profile: &str, result: String) -> bool {
    exists |trimmed: &str| #[trigger] profile_name_trim_rule(profile, trimmed)
        && sandbox_name_prefix_rule(trimmed@, 64, result@)
}

pub open spec fn requested_sandbox_name_rule(
    name: Option<String>, profile: &str, result: Result<SandboxAdmissionName, InvalidSandboxName>,
) -> bool {
    match (name, result) {
        (Some(original), Ok(SandboxAdmissionName::Exact(accepted))) => {
            explicit_name_result(original@, Ok(accepted))
        },
        (Some(original), Err(error)) => explicit_name_result(original@, Err(error)),
        (None, Ok(SandboxAdmissionName::Allocate(derived))) => derived_sandbox_name_rule(profile, derived),
        _ => false,
    }
}


pub open spec fn allocation_decimal_digits(number: u64) -> Seq<char>
    decreases number,
{
    let digit = (b'0' + (number % 10) as u8) as u8 as char;
    if number < 10 {
        seq![digit]
    } else {
        allocation_decimal_digits(number / 10).push(digit)
    }
}

pub open spec fn decimal_suffix_rule(prefix: Seq<char>, number: u64, result: String) -> bool {
    result@ == prefix + allocation_decimal_digits(number)
}

pub open spec fn allocated_sandbox_name_rule(base: &str, number: u64, result: Option<String>) -> bool {
    if number == 0 || !admissible_name_text(base@) {
        result is None
    } else if number == 1 {
        result is Some && result->0@ == base@
    } else {
        let suffix = seq!['-'] + allocation_decimal_digits(number);
        let size = encode_utf8(suffix).len();
        let output = result->0@;
        let prefix = output.take(output.len() - suffix.len());
        &&& result is Some
        &&& size <= 21
        &&& output.len() >= suffix.len()
        &&& encode_utf8(output).len() <= 64
        &&& sandbox_name_prefix_rule(base@, (64 - size) as usize, prefix)
        &&& output == prefix + suffix
    }
}

}
