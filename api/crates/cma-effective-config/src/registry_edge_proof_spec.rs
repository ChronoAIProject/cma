::vstd::prelude::proof! {
    assert(name == crate::descriptor::descriptor_input(row).1[index as int]);
    assert(allowed == !invalid_edge(rows@, row, index as int));
}
