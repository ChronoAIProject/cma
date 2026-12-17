use super::{check, definition, WriteFlags};
use cmaeg_core::channel::Source;
use serde_json::json;

#[test]
fn native_whatsapp_group_authoring_accepts_explicit_selection_and_removal() {
    let original = definition(json!([crate::whatsapp::groups::tests::source_group()]));
    let flags = WriteFlags::default();
    check(None, &original, flags).unwrap();
    check(Some(&original), &original, flags).unwrap();

    let mut updated = original.clone();
    if let Source::Whatsapp { group_ids, .. } = &mut updated.sources[0] {
        group_ids.push("group-other".into());
    }
    check(Some(&original), &updated, flags).unwrap();

    if let Source::Whatsapp { group_ids, .. } = &mut updated.sources[0] {
        group_ids.clear();
    }
    check(Some(&original), &updated, flags).unwrap();
}
