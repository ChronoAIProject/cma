use cma_operation_runner::memory_write::{memory_workspace_renewal, memory_workspace_renewal_expiry, MemoryWorkspaceRenewal};
use cma_operation_runner::writer::lexically_before;
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease, MajorOpKind};
use vstd::prelude::*;
use vstd::utf8::encode_utf8;

verus! {
    pub fn memory_numbered_renewal_keeps_the_original_lease(
        original: &ActiveOpLease, owner: &str, other: &str, now: i64,
    )
        requires
            lease_facts(original).1 is RemoveWorkspace,
            lease_facts(original).4 == owner@,
            other@ != owner@,
            now < lease_facts(original).5,
            (now as int) + 5_000 >= lease_facts(original).5,
            (now as int) + 5_000 <= i64::MAX,
    {
        let kind = MajorOpKind::RemoveWorkspace;
        let legacy = memory_workspace_renewal(None, None, owner, now);
        let missing = memory_workspace_renewal(Some(kind), None, owner, now);
        let wrong = memory_workspace_renewal(Some(kind), Some(original), other, now);
        let live = memory_workspace_renewal(Some(kind), Some(original), owner, now);
        let absent_kind = memory_workspace_renewal(None, Some(original), owner, now);
        let wrong_kind = memory_workspace_renewal(Some(MajorOpKind::CreateWorkspace), Some(original), owner, now);
        let observed = original.observe();
        let expired = memory_workspace_renewal(Some(kind), Some(original), owner, observed.until_ms);
        let ghost old = lease_facts(original);
        let ghost expected = (old.0, old.1, old.2, old.3, old.4, (now as int + 5_000) as i64, old.6, old.7);
        let ghost keeps_lease = match &live {
            MemoryWorkspaceRenewal::Numbered(renewed) => lease_facts(renewed) == expected,
            _ => false,
        };
        assert(legacy is Legacy && missing is Decline && wrong is Decline && absent_kind is Decline && wrong_kind is Decline && expired is Decline && keeps_lease); // checks memory_workspace_renewal_result as memory_workspace_renewal_result with workspace_memory_renewal_client::memory_numbered_renewal_keeps_the_original_lease in workspace_memory_renewal::memory_numbered_renewal_keeps_the_original_lease
    }

    pub fn numbered_workspace_expiry_bounds_the_ordinary_grant(
        current: String, requested: String, numbered: String,
    )
        requires !lexically_before(encode_utf8(requested@), encode_utf8(current@)),
            lexically_before(encode_utf8(numbered@), encode_utf8(requested@)),
    {
        let ghost bound = numbered@;
        let capped = memory_workspace_renewal_expiry(current, requested, Some(numbered));
        assert(capped@ == bound); // checks memory_workspace_renewal_expiry_result as memory_workspace_renewal_expiry_result with workspace_memory_renewal_client::numbered_workspace_expiry_bounds_the_ordinary_grant in workspace_memory_renewal::numbered_workspace_expiry_bounds_the_ordinary_grant
    }

    pub fn ordinary_workspace_expiry_is_never_shortened(
        current: String, requested: String, numbered: String,
    )
        requires lexically_before(encode_utf8(requested@), encode_utf8(current@)),
            !lexically_before(encode_utf8(numbered@), encode_utf8(current@)),
    {
        let ghost retained = current@;
        let uncapped = memory_workspace_renewal_expiry(current, requested, Some(numbered));
        assert(uncapped@ == retained);
    }

    pub fn ordinary_workspace_expiry_keeps_the_later_time_without_numbered_custody(
        current: String, requested: String,
    ) {
        let ghost current_text = current@;
        let ghost requested_text = requested@;
        let expiry = memory_workspace_renewal_expiry(current, requested, None);
        proof {
            if lexically_before(encode_utf8(requested_text), encode_utf8(current_text)) {
                assert(expiry@ == current_text);
            } else {
                assert(expiry@ == requested_text);
            }
        }
    }
}
