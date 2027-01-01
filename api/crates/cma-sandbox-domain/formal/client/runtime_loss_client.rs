use cma_sandbox_domain::lease::{runtime_loss::*, MajorOpKind};
use vstd::prelude::*;

verus! {

pub fn check_runtime_loss_revive_result(
    kind: MajorOpKind, sandbox: &[u8], operation: &[u8], revision: u64,
) {
    let id: &[u8] = &[b'r', b'u', b'n', b't', b'i', b'm', b'e', b'-', b'l', b'o', b's', b's', b':', b's', b':', b'7'];
    let padded: &[u8] = &[b'r', b'u', b'n', b't', b'i', b'm', b'e', b'-', b'l', b'o', b's', b's', b':', b's', b':', b'0', b'7'];
    let target: &[u8] = &[b's'];
    let other: &[u8] = &[b't'];

    proof {
        reveal_with_fuel(runtime_loss_revision, 3);
        assert(runtime_loss_namespace().len() == 13);
        assert(id@.len() == 16 && target@.len() == 1 && other@.len() == 1);
        assert(id@.take(13) =~= runtime_loss_namespace());
        assert forall|i: int| 0 <= i < 13 implies #[trigger] id@[i] == runtime_loss_namespace()[i] by {
            assert(id@.take(13)[i] == id@[i]);
        }
        assert(id@[13] == target@[0] && id@[13] != other@[0]);
        assert(!runtime_loss_revive_result(MajorOpKind::ReviveSandbox, other@, id@, 7, true)) by {
            if runtime_loss_revive_result(MajorOpKind::ReviveSandbox, other@, id@, 7, true) {
                assert(id@[runtime_loss_namespace().len() as int + 0] == other@[0]);
                assert(id@[13] == other@[0]);
            }
        }
        assert forall|i: int| 0 <= i < target@.len() implies #[trigger] id@[13 + i] == target@[i] by {
            assert(i == 0);
        }
        assert(padded@.len() == 17 && padded@[15] == b'0');
        assert(id@[14] == b':');
        assert(runtime_loss_revision(id@, 15, 0) == Some(7));
    }
    let exact = runtime_loss_revive(MajorOpKind::ReviveSandbox, target, id, 7);
    let future = runtime_loss_revive(MajorOpKind::ReviveSandbox, target, id, 6);
    let wrong_sandbox = runtime_loss_revive(MajorOpKind::ReviveSandbox, other, id, 7);
    let wrong_kind = runtime_loss_revive(MajorOpKind::PauseSandbox, target, id, 7);
    let noncanonical = runtime_loss_revive(MajorOpKind::ReviveSandbox, target, padded, 7);
    assert(exact && !future && !wrong_sandbox && !wrong_kind && !noncanonical); // checks runtime_loss_revive_result with runtime_loss_client::check_runtime_loss_revive_result in lease_cases::runtime_loss_revive_requires_exact_sandbox_and_canonical_revision

    let eligible = runtime_loss_revive(kind, sandbox, operation, revision);
    assert(eligible ==> kind is ReviveSandbox);
    assert(eligible ==> operation@[(13 + sandbox@.len()) as int] == b':');
}

}
