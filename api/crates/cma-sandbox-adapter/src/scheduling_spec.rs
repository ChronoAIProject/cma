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

pub open spec fn scheduler_reason_rule(reason: &str) -> Option<&'static str> {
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
    if reason@ == "Insufficient cpu"@ {
        Some("cpu")
    } else if reason@ == "Insufficient memory"@ {
        Some("memory")
    } else if volume {
        Some("volume")
    } else if placement {
        Some("placement")
    } else if scheduler_edge_rule(bytes, b"exceeded quota: "@, Edge::Start) {
        Some("quota")
    } else {
        None
    }
}

pub open spec fn scheduler_class_seen(reported: Seq<&str>, label: &str, end: int) -> bool {
    exists |i: int| 0 <= i < end && (#[trigger] reported[i])@ == label@
}

pub open spec fn scheduler_class_step(
    before: Seq<&str>, reason: &str, after: Seq<&str>,
) -> bool {
    after == match scheduler_reason_rule(reason) {
        Some(label) if !scheduler_class_seen(before, label, before.len() as int) => before.push(label),
        _ => before,
    }
}

}
