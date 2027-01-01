::vstd::prelude::proof! {
    assert(dropped_suffix(rest@, end as int - width)) by {
        reveal_with_fuel(dropped_suffix, 2);
        assert(0 <= end as int - width < end);
        assert(trailing_space(rest@.take(end as int), (end as int - (end as int - width)) as usize));
        assert(exists |next: int| end as int - width < next <= rest@.len()
            && #[trigger] trailing_space(rest@.take(next), (next - (end as int - width)) as usize)
            && dropped_suffix(rest@, next));
    }
}
