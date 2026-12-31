::vstd::prelude::proof! {
    assert(collected_sizes(rows@, sizes@)) by {
        assert forall |i: int| 0 <= i < rows@.len()
            implies #[trigger] estimated_row(rows@[i], Some(sizes@[i])) by {
            assert(estimated_row(rows@[i], Some(sizes@[i])));
        }
    }
    assert(collected_budget(rows@, budget));
    reveal(registry_estimate);
}
