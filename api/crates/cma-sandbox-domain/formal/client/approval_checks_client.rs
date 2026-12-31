use cma_sandbox_domain::turn_timeout::approval_checks::{
    approval_clock_valid, hex, identifier, valid_approval_binding,
};
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_identifier(value: &str, max: usize) {
    let accepted = identifier(value, max);
    let space = identifier(" ", 1);
    let empty = identifier("", 1);
    proof {
        reveal_strlit(" ");
        reveal_strlit("");
        is_ascii_spec_bytes(" ");
    }
    assert(accepted ==> value.spec_bytes().len() <= max);
    assert(space && !empty); // checks timeout_identifier_rule with approval_checks_client::check_identifier in approval_checks::approval_binding_and_clock_keep_their_original_boundaries
}

pub fn check_hex(value: &str, len: usize) {
    let accepted = hex(value, len);
    let empty = hex("", 0);
    let short = hex("", 1);
    proof {
        reveal_strlit("");
        is_ascii_spec_bytes("");
    }
    assert(accepted ==> forall|i: int| 0 <= i < value.spec_bytes().len() ==> {
        let byte = #[trigger] value.spec_bytes()[i];
        48 <= byte <= 57 || 65 <= byte <= 70 || 97 <= byte <= 102
    });
    assert(empty && !short); // checks timeout_hex_rule with approval_checks_client::check_hex in approval_checks::approval_binding_and_clock_keep_their_original_boundaries
}

pub fn check_binding(digest: &str)
    requires digest.spec_bytes().len() == 64,
        forall|i: int| 0 <= i < 64 ==> (#[trigger] digest.spec_bytes()[i]) == 65,
{
    let valid = valid_approval_binding("o", "a", "p", digest);
    let absent_attempt = valid_approval_binding("o", "", "p", digest);
    proof {
        reveal_strlit("o");
        reveal_strlit("a");
        reveal_strlit("p");
        reveal_strlit("");
        is_ascii_spec_bytes("o");
        is_ascii_spec_bytes("a");
        is_ascii_spec_bytes("p");
    }
    assert(valid && !absent_attempt); // checks approval_binding_rule with approval_checks_client::check_binding in approval_checks::approval_binding_and_clock_keep_their_original_boundaries
}

pub fn check_clock(now: i64, valid_until: i64) {
    let within = approval_clock_valid(now, valid_until);
    let last = approval_clock_valid(99, 99);
    let late = approval_clock_valid(100, 99);
    assert(within ==> now <= valid_until);
    assert(last && !late); // checks approval_clock_rule with approval_checks_client::check_clock in approval_checks::approval_binding_and_clock_keep_their_original_boundaries
}

}
