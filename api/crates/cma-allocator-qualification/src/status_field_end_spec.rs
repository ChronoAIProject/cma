::vstd::prelude::proof! {
    assert(start <= status.len());
    assert(end <= value.len());
    assert(low <= high <= end);
    assert(start as int + low as int <= status.len() as int);
    assert(start as int + high as int <= status.len() as int);
}
