verus! {
use vstd::utf8::encode_utf8;

pub open spec fn valid_selection_names(names: Seq<String>, count: int) -> bool {
    forall|i: int| 0 <= i < count ==> {
        let bytes = encode_utf8((#[trigger] names[i])@);
        1 <= bytes.len() <= 253 && super::valid_metric_label_prefix(bytes, bytes.len() as int)
    }
}

pub open spec fn bounded_metrics_selection(
    cluster: &str,
    namespace: &str,
    names: Seq<String>,
    from: u64,
    to: u64,
    result: bool,
) -> bool {
    result == (super::valid_metric_label(cluster, true)
        && super::valid_metric_label(namespace, true)
        && 1 <= names.len() <= 100
        && valid_selection_names(names, names.len() as int)
        && 1 <= to as int - from as int <= 86_400)
}
}
