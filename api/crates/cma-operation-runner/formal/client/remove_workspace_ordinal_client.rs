use cma_operation_runner::fenced_timeout::{
    remove_workspace_identity::parse_removal_number,
    remove_workspace_offline::{removal_worktree_ordinal, removal_zero_prefix},
};
use vstd::prelude::*;

verus! {

pub fn positive_decimal_keeps_one_and_rejects_zero() {
    let one = parse_removal_number(&[b'1']);
    let zero = parse_removal_number(&[b'0']);
    assert(one == Some(1) && zero is None); // checks removal_number_result with remove_workspace_ordinal_client::positive_decimal_keeps_one_and_rejects_zero in remove_workspace_offline::worktree_ordinal_keeps_existing_unsigned_spellings
}

pub fn ordinal_binds_the_full_tag_and_positive_value(name: &str)
    requires vstd::utf8::encode_utf8(name@) == b"wt-"@ + seq![b'+', b'0', b'1'],
{
    let actual = removal_worktree_ordinal(name);
    proof {
        let bytes = vstd::utf8::encode_utf8(name@);
        assert(bytes.take(3) =~= b"wt-"@);
        assert(bytes.skip(3) =~= seq![b'+', b'0', b'1']);
        assert(bytes.skip(3).skip(1) =~= seq![b'0', b'1']);
        let digits = bytes.skip(3).skip(1);
        assert(forall |count: int| #[trigger] removal_zero_prefix(digits, count) ==> count == 1) by {
            assert(digits[0] == b'0' && digits[1] == b'1');
        }
    }
    assert(actual == Some(1)); // checks removal_worktree_ordinal_result with remove_workspace_ordinal_client::ordinal_binds_the_full_tag_and_positive_value in remove_workspace_offline::worktree_ordinal_keeps_existing_unsigned_spellings
}

}
