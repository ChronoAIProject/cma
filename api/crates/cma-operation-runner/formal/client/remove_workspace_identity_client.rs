use cma_operation_runner::fenced_timeout::remove_workspace_identity::{removal_suffix, scoped_removal_identity};
use cma_sandbox_domain::lease::RemovalIdentity;
use vstd::prelude::*;

verus! {

pub fn removal_prefix_keeps_the_exact_tail() {
    let tail = removal_suffix(&[11, 22, 33], &[11, 22]);
    let absent = removal_suffix(&[11, 22, 33], &[11, 23]);
    assert((tail matches Some(bytes) && bytes@ =~= seq![33u8]) && absent is None); // checks removal_suffix_rule with remove_workspace_identity_client::removal_prefix_keeps_the_exact_tail in remove_workspace_identity::removal_identity_requires_the_exact_tag_and_positive_decimal
}

pub fn removal_identity_keeps_the_selected_tag(workspace: &str, raw: &str)
    requires
        raw@.len() > 0,
        vstd::utf8::encode_utf8(raw@) ==
            vstd::utf8::encode_utf8("workspace:"@ + workspace@) + b":remove:"@ + seq![b'1'],
{
    let identity = scoped_removal_identity(workspace, raw);
    let ghost prefix = vstd::utf8::encode_utf8("workspace:"@ + workspace@);
    let ghost bytes = vstd::utf8::encode_utf8(raw@);
    let ghost tail = bytes.skip(prefix.len() as int);
    assert(bytes.take(prefix.len() as int) =~= prefix);
    assert(tail =~= b":remove:"@ + seq![b'1']);
    assert(tail.take(b":remove:"@.len() as int) =~= b":remove:"@);
    assert(tail.skip(b":remove:"@.len() as int) =~= seq![b'1']);
    assert(identity == Some(RemovalIdentity::Revision(1))); // checks scoped_removal_identity_rule with remove_workspace_identity_client::removal_identity_keeps_the_selected_tag in remove_workspace_identity::removal_identity_requires_the_exact_tag_and_positive_decimal
}

}
