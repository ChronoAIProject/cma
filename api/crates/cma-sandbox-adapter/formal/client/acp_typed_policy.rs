use cma_sandbox_adapter::hosted_acp_typed_policy::*;
use vstd::prelude::*;

verus! {

pub fn shape(nodes: usize, depth: usize) {
    let actual = typed_shape_allowed(nodes, depth);
    let boundary = typed_shape_allowed(8192,64);
    let nodes_over = typed_shape_allowed(8193,64);
    let depth_over = typed_shape_allowed(1,65);
    assert((actual == (nodes <= 8192 && depth <= 64)) && boundary && !nodes_over && !depth_over); // checks typed_shape_rule with acp_typed_policy::shape in acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
}

pub fn string(bytes: usize, maximum: usize) {
    let actual = typed_string_allowed(bytes, maximum);
    let boundary = typed_string_allowed(4194304,4194304);
    let excess = typed_string_allowed(4194305,4194304);
    assert(actual == (bytes <= maximum) && boundary && !excess); // checks typed_string_rule with acp_typed_policy::string in acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
}

pub fn add(a: usize, b: usize) {
    let actual = typed_layout_add(a,b);
    let exact = typed_layout_add(10,12);
    let overflow = typed_layout_add(usize::MAX,1);
    assert((match actual { Some(total) => total as int == a as int + b as int, None => a as int + b as int > usize::MAX as int }) && exact == Some(22) && overflow is None); // checks typed_layout_add_rule with acp_typed_policy::add in acp_typed_policy::typed_layout_decisions_match_original_bounds
}

pub fn mul(a: usize, b: usize) {
    let actual = typed_layout_mul(a,b);
    let exact = typed_layout_mul(10,12);
    let overflow = typed_layout_mul(usize::MAX,2);
    assert((match actual { Some(total) => total as int == a as int * b as int, None => a as int * b as int > usize::MAX as int }) && exact == Some(120) && overflow is None); // checks typed_layout_mul_rule with acp_typed_policy::mul in acp_typed_policy::typed_layout_decisions_match_original_bounds
}

pub fn growth(length: usize, factor: usize) {
    let actual = typed_growth_slots(length,factor);
    let empty = typed_growth_slots(0,2);
    let small = typed_growth_slots(1,2);
    let more = typed_growth_slots(5,3);
    let overflow = typed_growth_slots(usize::MAX,3);
    assert((if length == 0 { actual == Some(0usize) } else { match actual { Some(slots) => slots as int == if (length as int * factor as int) < 4 { 4 } else { length as int * factor as int }, None => length as int * factor as int > usize::MAX as int } }) && empty == Some(0) && small == Some(4) && more == Some(15) && overflow is None); // checks typed_growth_slots_rule with acp_typed_policy::growth in acp_typed_policy::typed_layout_decisions_match_original_bounds
}

pub fn peak(a: usize, b: usize) {
    let actual = typed_peak(a,b);
    let left = typed_peak(7,3);
    let right = typed_peak(3,7);
    assert(actual == (if a >= b { a } else { b }) && left == 7 && right == 7); // checks typed_peak_rule with acp_typed_policy::peak in acp_typed_policy::typed_layout_decisions_match_original_bounds
}

}
