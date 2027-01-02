//! Qualification of a retained runtime-loss operation ID.

use super::MajorOpKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_loss_spec.rs");

// Rule — Only a Revive for this Sandbox and a canonical revision at or below its current revision is runtime-loss recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures runtime_loss_revive_result(kind, sandbox@, operation@, revision, result),
))]
pub fn runtime_loss_revive(
    kind: MajorOpKind,
    sandbox: &[u8],
    operation: &[u8],
    revision: u64,
) -> bool {
    let prefix = [
        b'r', b'u', b'n', b't', b'i', b'm', b'e', b'-', b'l', b'o', b's', b's', b':',
    ];
    if !matches!(kind, MajorOpKind::ReviveSandbox)
        || operation.len() < prefix.len()
        || operation.len() - prefix.len() <= sandbox.len()
    {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            kind is ReviveSandbox,
            prefix@ == runtime_loss_namespace(),
            prefix.len() + sandbox.len() < operation.len(),
            index <= prefix.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] operation@[i] == prefix@[i],
        decreases prefix.len() - index,
    ))]
    while index < prefix.len() {
        if operation[index] != prefix[index] {
            return false;
        }
        index += 1;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            kind is ReviveSandbox,
            prefix@ == runtime_loss_namespace(),
            prefix.len() + sandbox.len() < operation.len(),
            index <= sandbox.len(),
            forall|i: int| 0 <= i < prefix.len() ==> #[trigger] operation@[i] == prefix@[i],
            forall|i: int| 0 <= i < index ==> #[trigger] operation@[prefix.len() + i] == sandbox@[i],
        decreases sandbox.len() - index,
    ))]
    while index < sandbox.len() {
        if operation[prefix.len() + index] != sandbox[index] {
            return false;
        }
        index += 1;
    }

    let separator = prefix.len() + sandbox.len();
    if operation[separator] != b':' {
        return false;
    }
    let start = separator + 1;
    if start == operation.len() || (operation.len() - start > 1 && operation[start] == b'0') {
        return false;
    }

    let mut value = 0_u64;
    let mut index = start;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            kind is ReviveSandbox,
            prefix@ == runtime_loss_namespace(),
            separator == prefix.len() + sandbox.len(),
            start == separator + 1,
            start < operation.len(),
            start <= index <= operation.len(),
            operation@[separator as int] == b':',
            operation.len() - start == 1 || operation@[start as int] != b'0',
            forall|i: int| 0 <= i < prefix.len() ==> #[trigger] operation@[i] == prefix@[i],
            forall|i: int| 0 <= i < sandbox.len() ==> #[trigger] operation@[prefix.len() + i] == sandbox@[i],
            runtime_loss_revision(operation@, index as int, value as int)
                == runtime_loss_revision(operation@, start as int, 0),
            value <= revision,
        decreases operation.len() - index,
    ))]
    while index < operation.len() {
        let digit = operation[index];
        if !digit.is_ascii_digit() {
            return false;
        }
        let next = u128::from(value) * 10 + u128::from(digit - b'0');
        if next > u128::from(revision) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn runtime_loss_revision_never_decreases(operation: Seq<u8>, index: int, value: int)
                    requires 0 <= index <= operation.len(), value >= 0
                    ensures runtime_loss_revision(operation, index, value) matches Some(parsed) ==> parsed >= value
                    decreases operation.len() - index
                {
                    if index < operation.len() && b'0' <= operation[index] <= b'9' {
                        runtime_loss_revision_never_decreases(operation, index + 1, value * 10 + operation[index] as int - b'0');
                    }
                }

                runtime_loss_revision_never_decreases(operation@, index as int + 1, next as int);
            }
            return false;
        }
        value = next as u64;
        index += 1;
    }
    true
}
