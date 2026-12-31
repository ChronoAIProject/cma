use super::order::ordered_permutation;
use vstd::std_specs::vec::axiom_vec_index_decreases;

verus! {
    pub open spec fn canonical_tree<T>(input: &JsonTree<'_, T>, output: &JsonTree<'_, T>) -> bool
        decreases input,
    {
        match (input, output) {
            (JsonTree::Scalar(before), JsonTree::Scalar(after)) => before == after,
            (JsonTree::Array(before), JsonTree::Array(after)) => {
                &&& before@.len() == after@.len()
                &&& forall |i: int| 0 <= i < before@.len()
                    ==> canonical_tree(&(#[trigger] before@[i]), &(#[trigger] after@[i]))
            }
            (JsonTree::Object(before), JsonTree::Object(after)) => {
                exists |unsorted: Seq<(&str, JsonTree<'_, T>)>|
                    #[trigger] ordered_permutation(unsorted, after@)
                    && unsorted.len() == before@.len()
                    && forall |i: int| 0 <= i < before@.len()
                        ==> before@[i].0@ == unsorted[i].0@
                            && canonical_tree(&(#[trigger] before@[i]).1, &(#[trigger] unsorted[i]).1)
            }
            _ => false,
        }
    }

    pub open spec fn object_child<T>(
        input: Seq<(&str, JsonTree<'_, T>)>,
        output: Seq<(&str, JsonTree<'_, T>)>,
        i: int,
    ) -> bool
        recommends 0 <= i < input.len(), 0 <= i < output.len(),
    {
        &&& input[i].0@ == output[i].0@
        &&& canonical_tree(&input[i].1, &output[i].1)
    }
}
