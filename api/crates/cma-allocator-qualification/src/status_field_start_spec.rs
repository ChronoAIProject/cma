::vstd::prelude::proof! {
    assert(crate::rules::status_field_at(status@, prefix@, offset as int));
    assert(offset as int + prefix.len() as int <= status.len() as int);
}
