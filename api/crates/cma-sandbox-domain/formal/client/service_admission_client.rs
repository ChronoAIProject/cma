use cma_sandbox_domain::sandbox::service_admission::{allocated_sandbox_name, append_allocation_decimal, derived_name, exact_name, requested_name, sandbox_name_prefix, trim_profile_name, valid_explicit_name, SandboxAdmissionName};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::{encode_scalar, encode_utf8, encode_utf8_push};

verus! {

pub fn check_explicit_sandbox_name(name: &str) {
    let valid = valid_explicit_name(name);
    assert(valid ==> name.spec_bytes().len() <= 64); // checks explicit_sandbox_name_rule with service_admission_client::check_explicit_sandbox_name in service_admission::explicit_names_count_utf8_bytes_and_keep_existing_refusals
    assert(valid ==> forall |i: int| 0 <= i < name@.len() ==> #[trigger] name@[i] != '\0');
    let blank = valid_explicit_name("");
    let short = valid_explicit_name("x");
    proof {
        reveal_strlit("");
        reveal_strlit("x");
        assert(""@.len() == 0);
        assert("x"@ =~= Seq::<char>::empty().push('x'));
        encode_utf8_push(Seq::<char>::empty(), 'x');
        assert("x".spec_bytes().len() == 1);
        assert(exists |i: int| 0 <= i < "x"@.len() && !(#[trigger] "x"@[i]).is_whitespace());
        assert(forall |i: int| 0 <= i < "x"@.len() ==> #[trigger] "x"@[i] != '\0');
    }
    assert(!blank && short);
}


pub fn check_sandbox_name_prefix(value: &str) {
    let prefix = sandbox_name_prefix(value, 64);
    let ghost count = prefix@.len() as int;
    assert(count < value@.len() ==> encode_utf8(prefix@).len() + encode_scalar(value@[count] as u32).len() > 64); // checks sandbox_name_prefix_rule with service_admission_client::check_sandbox_name_prefix in service_admission::profile_prefix_preserves_the_longest_utf8_boundary
    assert(encode_utf8(prefix@).len() <= 64 && prefix@ == value@.take(count));
    let short = sandbox_name_prefix("éx", 64);
    proof {
        reveal_strlit("éx");
        let first = Seq::<char>::empty().push('é');
        assert("éx"@ =~= first.push('x'));
        encode_utf8_push(Seq::<char>::empty(), 'é');
        encode_utf8_push(first, 'x');
        assert(encode_utf8("éx"@).len() == 3);
        assert(0 <= short@.len() <= 2);
        if short@.len() < 2 {
            assert(short@ == "éx"@.take(short@.len() as int));
            if short@.len() == 0 {
                assert(short@ =~= Seq::<char>::empty());
                assert(encode_utf8(short@).len() == 0);
            } else {
                assert(short@.len() == 1);
                assert("éx"@.take(1) =~= first);
                assert(encode_utf8(short@).len() == 2);
            }
            assert(encode_scalar("éx"@[short@.len() as int] as u32).len() <= 2);
        }
    }
    assert(short@ =~= "éx"@);
}


pub fn check_profile_name_trim(value: &str) {
    let result = trim_profile_name(value);
    assert(result@.len() == 0 || !result@[0].is_whitespace() && !result@.last().is_whitespace()); // checks profile_name_trim_rule with service_admission_client::check_profile_name_trim in service_admission::profile_trim_precedes_the_utf8_prefix
    let empty = trim_profile_name("");
    let one = trim_profile_name("x");
    proof {
        reveal_strlit("");
        reveal_strlit("x");
        assert(!"x"@[0].is_whitespace());
    }
    assert(empty@.len() == 0 && one@ =~= "x"@);
}


pub fn check_exact_name(name: String) {
    let ghost original = name@;
    let result = exact_name(name);
    assert(match result { Ok(accepted) => accepted@ == original, Err(_) => true }); // checks explicit_name_result with service_admission_client::check_exact_name in service_admission::requested_name_keeps_original_explicit_text
    let refused = exact_name(String::new());
    assert(refused is Err);
}

pub fn check_derived_name() {
    let derived = derived_name("x");
    proof { reveal_strlit("x"); assert(!"x"@[0].is_whitespace()); }
    assert(derived@ =~= "x"@); // checks derived_sandbox_name_rule with service_admission_client::check_derived_name in service_admission::requested_name_keeps_original_explicit_text
}

pub fn check_requested_name(name: String) {
    let ghost original = name@;
    let explicit = requested_name(Some(name), "other");
    let refused = requested_name(Some(String::new()), "other");
    let fallback = requested_name(None, "x");
    assert(match explicit { Ok(SandboxAdmissionName::Exact(accepted)) => accepted@ == original, Ok(_) => false, Err(_) => true }); // checks requested_sandbox_name_rule with service_admission_client::check_requested_name in service_admission::requested_name_keeps_original_explicit_text
    assert(refused is Err);
    assert(matches!(fallback, Ok(SandboxAdmissionName::Allocate(_))));
}


pub fn check_allocation_decimal() {
    let rendered = append_allocation_decimal("-".to_owned(), 42);
    proof {
        reveal_strlit("-");
        reveal_strlit("-42");
        reveal_with_fuel(cma_sandbox_domain::sandbox::service_admission::allocation_decimal_digits, 3);
    }
    assert(rendered@ =~= "-42"@); // checks decimal_suffix_rule with service_admission_client::check_allocation_decimal in service_admission::allocation_number_formats_canonically
}

pub fn check_allocated_sandbox_name(base: &str) {
    let zero = allocated_sandbox_name(base, 0);
    assert(zero is None); // checks allocated_sandbox_name_rule with service_admission_client::check_allocated_sandbox_name in service_admission::allocated_names_validate_and_leave_room_for_the_suffix
    let one = allocated_sandbox_name(base, 1);
    assert(one is Some ==> one->0@ == base@);
    let short = allocated_sandbox_name("x", 2);
    proof {
        reveal_strlit("x");
        reveal_strlit("x-2");
        assert("x"@ =~= Seq::<char>::empty().push('x'));
        encode_utf8_push(Seq::<char>::empty(), 'x');
        assert(encode_utf8("x"@).len() == 1);
        assert(exists |i: int| 0 <= i < "x"@.len() && !(#[trigger] "x"@[i]).is_whitespace());
        assert(forall |i: int| 0 <= i < "x"@.len() ==> #[trigger] "x"@[i] != '\0');
        reveal_with_fuel(cma_sandbox_domain::sandbox::service_admission::allocation_decimal_digits, 2);
        let dash = Seq::<char>::empty().push('-');
        let suffix = dash.push('2');
        encode_utf8_push(Seq::<char>::empty(), '-');
        encode_utf8_push(dash, '2');
        assert(encode_utf8(suffix).len() == 2);
        assert(short is Some);
        let prefix = short->0@.take(short->0@.len() - 2);
        assert(prefix.len() <= 1);
        if prefix.len() == 0 {
            assert(prefix =~= Seq::<char>::empty());
            assert(encode_scalar("x"@[0] as u32).len() == 1);
        }
        assert(prefix =~= "x"@);
        assert("x-2"@ =~= seq!['x', '-', '2']);
        assert(prefix + suffix =~= "x-2"@);
    }
    assert(short is Some && short->0@ =~= "x-2"@);
}

}
