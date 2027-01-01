use cma_sandbox_domain::worktree::naming::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_number(zero: &str, one: &str, bare: &str)
    requires
        one.spec_bytes() =~= "wt-".spec_bytes() + seq![b'+', b'0', b'1'],
        zero.spec_bytes() =~= "wt-".spec_bytes() + seq![b'0'],
        bare.spec_bytes() =~= "wt-".spec_bytes() + seq![b'+'],
{
    let first = has_worktree_number(one);
    let none = has_worktree_number(zero);
    let sign = has_worktree_number(bare);
    proof {
        let start = "wt-".spec_bytes().len() as int;
        reveal_with_fuel(number_value, 4);
        assert(one.spec_bytes().take(start) =~= "wt-".spec_bytes());
        assert(number_value(one.spec_bytes(), start + 1, start + 3) == 1);
        assert(number_value(zero.spec_bytes(), start, start + 1) == 0);
    }
    assert(first && !none && !sign); // checks worktree_number_rule with worktree_naming_client::check_number in agent_recovery::a_worktree_name_carries_a_positive_number
}

pub fn check_branch(name: &str, branch: &str, other: &str)
    requires branch.spec_bytes() == "cma/".spec_bytes() + name.spec_bytes(), other.spec_bytes() != branch.spec_bytes(),
{
    let own = is_worktree_branch(branch, name);
    let foreign = is_worktree_branch(other, name);
    assert(own && !foreign); // checks worktree_branch_rule with worktree_naming_client::check_branch in agent_recovery::the_branch_repeats_the_worktree_name
}

} // verus!
