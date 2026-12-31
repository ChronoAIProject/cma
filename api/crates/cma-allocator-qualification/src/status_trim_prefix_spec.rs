::vstd::prelude::proof! {
    assert(dropped_prefix(bytes@, start as int + width)) by {
        reveal_with_fuel(dropped_prefix, 2);
        assert(0 <= start < start as int + width);
        assert(leading_space(bytes@.skip(start as int), ((start as int + width) - start) as usize));
        assert(exists |previous: int| 0 <= previous < start as int + width
            && #[trigger] leading_space(bytes@.skip(previous), ((start as int + width) - previous) as usize)
            && dropped_prefix(bytes@, previous));
    }
}
