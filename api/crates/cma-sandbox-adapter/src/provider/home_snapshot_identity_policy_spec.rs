verus! {

pub open spec fn home_snapshot_class_byte(byte: u8) -> bool {
    b'a' <= byte <= b'z' || b'0' <= byte <= b'9' || byte == b'-'
}

pub open spec fn home_snapshot_class_rule(name: Seq<u8>, valid: bool) -> bool {
    valid == ((name.len() == 0 || (name[0] != b'-' && name[name.len() - 1] != b'-'))
        && forall |i: int| 0 <= i < name.len() ==> home_snapshot_class_byte(#[trigger] name[i]))
}

pub open spec fn home_snapshot_spec_rule(
    class: &str, source_pvc: &str, observed: HomeSnapshotSpec, matches: bool,
) -> bool {
    matches == (observed.fields == 2 && observed.source_fields == Some(1)
        && observed.class is Some && observed.class->Some_0@ == class@
        && observed.source_pvc is Some && observed.source_pvc->Some_0@ == source_pvc@)
}

pub open spec fn home_snapshot_health_rule(
    deleting: bool, controller_error: bool, health: HomeSnapshotHealth,
) -> bool {
    if deleting {
        health is Releasing
    } else if controller_error {
        health is CaptureFailed
    } else {
        health is ReadStatus
    }
}

pub open spec fn home_snapshot_capture_rule(
    captured_at: Option<&str>, ready: bool, content: Option<&str>, valid: bool,
) -> bool {
    valid == ((ready ==> captured_at is Some)
        && (captured_at is Some ==> (content is Some && content->Some_0@.len() > 0)))
}

pub open spec fn home_snapshot_status_field_rule<T>(observed: Option<Option<T>>, result: Result<Option<T>, ()>) -> bool {
    match observed {
        None => result == Ok(None),
        Some(Some(value)) => result == Ok(Some(value)),
        Some(None) => result == Err(()),
    }
}

}
