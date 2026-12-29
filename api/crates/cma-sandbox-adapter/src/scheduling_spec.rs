use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn scheduler_edge_offset(text: Seq<u8>, expected: Seq<u8>, edge: Edge) -> int {
    match edge {
        Edge::Start => 0,
        Edge::End => text.len() as int - expected.len() as int,
    }
}

pub open spec fn scheduler_edge_prefix(
    text: Seq<u8>, expected: Seq<u8>, offset: int, count: int,
) -> bool {
    forall |i: int| 0 <= i < count ==> text[offset + i] == #[trigger] expected[i]
}

pub open spec fn scheduler_edge_rule(text: Seq<u8>, expected: Seq<u8>, edge: Edge) -> bool {
    expected.len() <= text.len()
        && scheduler_edge_prefix(
            text, expected, scheduler_edge_offset(text, expected, edge), expected.len() as int,
        )
}

// The scheduler vocabulary identifies five diagnostic classes in priority order.
// A clause outside that vocabulary is never emitted verbatim or as a label.
pub open spec fn scheduler_reason_rule(reason: &str, result: Option<&'static str>) -> bool {
    let bytes = reason.spec_bytes();
    let volume =
        reason@ == "node(s) had volume node affinity conflict"@
        || reason@ == "pod has unbound immediate PersistentVolumeClaims"@
        || reason@ == "node(s) didn't find available persistent volumes to bind"@
        || reason@ == "node(s) did not have enough free storage"@
        || reason@ == "node(s) exceed max volume count"@
        || (scheduler_edge_rule(bytes, b"persistentvolumeclaim \""@, Edge::Start)
            && (scheduler_edge_rule(bytes, b"\" not found"@, Edge::End)
                || scheduler_edge_rule(bytes, b"\" is being deleted"@, Edge::End)));
    let placement =
        reason@ == "node(s) didn't match Pod's node affinity/selector"@
        || reason@ == "node(s) didn't match pod topology spread constraints"@
        || reason@ == "node(s) didn't match pod affinity rules"@
        || reason@ == "node(s) didn't match pod anti-affinity rules"@
        || reason@ == "node(s) didn't satisfy existing pods anti-affinity rules"@
        || reason@ == "node(s) were unschedulable"@
        || reason@ == "node(s) didn't have free ports for the requested pod ports"@
        || reason@ == "no nodes available to schedule pods"@
        || scheduler_edge_rule(bytes, b"node(s) had untolerated taint {"@, Edge::Start);
    let cpu = reason@ == "Insufficient cpu"@;
    let memory = reason@ == "Insufficient memory"@;
    let quota = scheduler_edge_rule(bytes, b"exceeded quota: "@, Edge::Start);
    let applicable_volume = !cpu && !memory && volume;
    let applicable_placement = !cpu && !memory && !volume && placement;
    let applicable_quota = !cpu && !memory && !volume && !placement && quota;
    &&& (result == Some("cpu")) == cpu
    &&& (result == Some("memory")) == (!cpu && memory)
    &&& (result == Some("volume")) == applicable_volume
    &&& (result == Some("placement")) == applicable_placement
    &&& (result == Some("quota")) == applicable_quota
    &&& (result is None) == (!cpu && !memory && !volume && !placement && !quota)
    &&& (result is None || result == Some("cpu") || result == Some("memory")
        || result == Some("volume") || result == Some("placement") || result == Some("quota"))
}

pub open spec fn scheduler_class_seen(reported: Seq<&str>, label: &str, end: int) -> bool {
    exists |i: int| 0 <= i < end && (#[trigger] reported[i])@ == label@
}

pub open spec fn scheduler_class_step(
    before: Seq<&str>, reason: &str, after: Seq<&str>,
) -> bool {
    exists |class: Option<&'static str>| scheduler_reason_rule(reason, class) && (
        match class {
            Some(label) if !scheduler_class_seen(before, label, before.len() as int) =>
                after == before.push(label),
            _ => after == before,
        }
    )
}

}
