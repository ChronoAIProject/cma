use crate::enforcement::{lowercase_hex, same_bytes};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub open spec fn github_route_rule(selector: Seq<u8>, named: bool, catalog: Seq<u8>, service: Seq<u8>, result: bool) -> bool {
        result <==> (named && same_bytes(selector, b"api-github"@))
            || (!named && (same_bytes(selector, catalog) || same_bytes(selector, service)))
    }

    pub open spec fn scope_control_at(id: Seq<u8>, at: int) -> bool {
        id[at] < 32 || id[at] == 127 || (at + 1 < id.len() && id[at] == 194 && 128 <= id[at + 1] <= 159)
    }

    pub open spec fn mutation_scope_id_rule(id: Seq<u8>, result: bool) -> bool {
        result <==> 1 <= id.len() <= 256
            && (forall|at: int| 0 <= at < id.len() ==> !#[trigger] scope_control_at(id, at))
    }

    pub open spec fn mutation_envelope_rule(origin: u64, accepted: u64, operation: Seq<u8>, action_length: usize, result: bool) -> bool {
        result <==> lowercase_hex(operation, 64) && 1 <= action_length <= 64 && 1 <= origin <= accepted
    }

    pub open spec fn descendants_code_rule(descendants: Descendants, result: i64) -> bool {
        &&& (result == 0 <==> descendants == Descendants::Preserve)
        &&& (result == 1 <==> descendants == Descendants::Invalidate)
        &&& (result == 2 <==> descendants == Descendants::ActivateOnSuccess)
    }

    pub open spec fn workspace_admission_rule(workspace: bool, descendants: Descendants, result: Option<bool>) -> bool {
        &&& (result.is_some() <==> workspace && descendants != Descendants::Preserve)
        &&& (result == Some(true) <==> workspace && descendants == Descendants::Invalidate)
    }

    pub open spec fn home_binding_rule(disk: (u8, &[u8], &[u8]), expected: (u8, &[u8], &[u8]), generation: u64, restore: Option<&[u8]>, result: bool) -> bool {
        result <==> generation > 0
            && (restore.is_some() ==> lowercase_hex(restore.unwrap()@, 64))
            && disk.0 == expected.0 && same_bytes(disk.1@, expected.1@) && same_bytes(disk.2@, expected.2@)
    }

    pub open spec fn install_record_identity_rule(disk: (u8, &[u8]), expected: (u8, &[u8]), result: bool) -> bool {
        result <==> disk.0 == expected.0 && same_bytes(disk.1@, expected.1@)
    }

    pub open spec fn install_receipt_identity_rule(disk: (&[u8], &[u8], usize), expected: (&[u8], &[u8], usize), result: bool) -> bool {
        result <==> disk.2 == expected.2 && same_bytes(disk.1@, expected.1@) && same_bytes(disk.0@, expected.0@)
    }
    pub open spec fn admission_fence_present_rule(accepted: u64, result: bool) -> bool {
        result <==> accepted >= 1
    }

    pub open spec fn admission_fence_rule(accepted: u64, scoped: u64, historical: Option<u64>, result: Option<u64>) -> bool {
        &&& (result.is_none() <==> accepted >= scoped && (historical.is_some() ==> accepted >= historical.unwrap()))
        &&& (accepted < scoped ==> result == Some(scoped))
        &&& (accepted >= scoped && historical.is_some() && accepted < historical.unwrap() ==> result == historical)
    }
}
