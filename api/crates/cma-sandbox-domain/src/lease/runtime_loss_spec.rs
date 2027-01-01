verus! {

pub open spec fn runtime_loss_namespace() -> Seq<u8> {
    seq![b'r', b'u', b'n', b't', b'i', b'm', b'e', b'-', b'l', b'o', b's', b's', b':']
}

// Interpret the remaining decimal digits without an integer limit.
pub open spec fn runtime_loss_revision(operation: Seq<u8>, index: int, value: int) -> Option<int>
    decreases operation.len() - index
{
    if index < 0 || index > operation.len() {
        None
    } else if index == operation.len() {
        Some(value)
    } else if b'0' <= operation[index] <= b'9' {
        runtime_loss_revision(operation, index + 1, value * 10 + operation[index] as int - b'0')
    } else {
        None
    }
}

pub open spec fn runtime_loss_revive_result(
    kind: MajorOpKind, sandbox: Seq<u8>, operation: Seq<u8>, revision: u64, result: bool,
) -> bool {
    let prefix = runtime_loss_namespace();
    let separator: int = (prefix.len() + sandbox.len()) as int;
    let start: int = separator + 1;
    result <==> (
        kind is ReviveSandbox
        && operation.len() > start
        && (forall|i: int| 0 <= i < prefix.len() ==> #[trigger] operation[i] == prefix[i])
        && (forall|i: int| 0 <= i < sandbox.len() ==> #[trigger] operation[prefix.len() + i] == sandbox[i])
        && operation[separator] == b':'
        && (operation.len() - start == 1 || operation[start] != b'0')
        && (runtime_loss_revision(operation, start, 0) matches Some(value) && value <= revision)
    )
}

}
