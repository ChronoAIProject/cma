//! The name of a Worktree carries its number, and the branch carries the name.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("naming_spec.rs");

// Rule — A Worktree name is `wt-` and a decimal number from 1 to the largest u64, with an optional plus sign and any leading zeros.
#[cfg_attr(verus_keep_ghost, verus_spec(numbered => ensures worktree_number_rule(name, numbered)))]
pub fn has_worktree_number(name: &str) -> bool {
    let bytes = name.as_bytes();
    let prefix = "wt-".as_bytes();
    if !bytes.starts_with(prefix) {
        return false;
    }
    let mut index = prefix.len();
    if index < bytes.len() && bytes[index] == b'+' {
        index += 1;
    }
    if index == bytes.len() {
        return false;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost first = index; }
    let mut value = 0u64;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes@ == name.spec_bytes(),
            prefix@ == "wt-".spec_bytes(),
            prefix@.is_prefix_of(bytes@),
            first == (if prefix@.len() < bytes@.len() && bytes@[prefix@.len() as int] == b'+' { prefix@.len() + 1 } else { prefix@.len() }),
            first < bytes.len(),
            first <= index <= bytes.len(),
            only_digits(bytes@, first as int, index as int),
            value as int == number_value(bytes@, first as int, index as int),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !byte.is_ascii_digit() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!only_digits(bytes@, first as int, bytes@.len() as int)); }
            return false;
        }
        let digit = (byte - b'0') as u64;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(number_value, 2);
            assert(only_digits(bytes@, first as int, index as int + 1));
        }
        if value > (u64::MAX - digit) / 10 {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn value_never_falls(name: Seq<u8>, first: int, part: int, end: int)
                    requires 0 <= first <= part <= end <= name.len(), only_digits(name, first, end),
                    ensures 0 <= number_value(name, first, part) <= number_value(name, first, end),
                    decreases end - first,
                {
                    reveal_with_fuel(number_value, 2);
                    if first < end {
                        assert(b'0' <= name[end - 1] <= b'9');
                        value_never_falls(name, first, if part < end { part } else { end - 1 }, end - 1);
                    }
                }
                if only_digits(bytes@, first as int, bytes@.len() as int) {
                    value_never_falls(bytes@, first as int, index as int + 1, bytes@.len() as int);
                }
            }
            return false;
        }
        value = 10 * value + digit;
        index += 1;
    }
    value > 0
}

// Rule — The branch of a Worktree is `cma/` and the name, byte for byte.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures worktree_branch_rule(branch, name, own)))]
pub fn is_worktree_branch(branch: &str, name: &str) -> bool {
    let branch = branch.as_bytes();
    let prefix = "cma/".as_bytes();
    let name = name.as_bytes();
    if !branch.starts_with(prefix) {
        return false;
    }
    let rest = &branch[prefix.len()..branch.len()];
    let own = rest.len() == name.len() && rest.ends_with(name);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(rest@ =~= branch@.skip(prefix@.len() as int));
        assert(branch@ =~= branch@.take(prefix@.len() as int) + rest@);
        assert((prefix@ + name@).skip(prefix@.len() as int) =~= name@);
        assert(rest@.subrange(0, rest@.len() as int) =~= rest@);
        assert(prefix@ =~= branch@.take(prefix@.len() as int));
        if rest@.len() == name@.len() {
            assert(name@.is_suffix_of(rest@) ==> rest@ =~= name@);
            assert(rest@ == name@ ==> name@.is_suffix_of(rest@));
        }
        assert(rest@ == name@ ==> branch@ =~= prefix@ + name@);
        assert(branch@ == prefix@ + name@ ==> rest@ =~= name@);
    }
    own
}
