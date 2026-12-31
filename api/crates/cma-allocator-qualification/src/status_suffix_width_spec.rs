::vstd::prelude::proof! {
    assert(suffix@ =~= bytes@.skip(len as int - width));
    assert(suffix@.take(width as int) =~= suffix@);
    assert(unicode_space(bytes@.skip(len as int - width)) <==> leading == width);
}
