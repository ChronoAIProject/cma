use crate::enforcement::{matches_at, same_bytes};
use crate::ledger_descriptor::descriptor_path_rule;
use crate::ledger_import_inventory::{decimal_digit, decimal_prefix};

verus! {

pub open spec fn seal_header_rule(
    header: SealHeader<'_>, expected: Seq<u8>, max_files: usize, accepted: bool,
) -> bool {
    accepted <==> {
        &&& same_bytes(header.format@, b"runtime-ledger-plan-seal-v1"@)
        &&& same_bytes(header.admission@, b"import_held"@)
        &&& same_bytes(header.writer_exclusion@, b"unproved"@)
        &&& same_bytes(header.plan_digest@, expected)
        &&& header.files <= max_files
    }
}

pub open spec fn seal_plan_header_rule(plan: PlanHeader<'_>, expected: Seq<u8>, accepted: bool) -> bool {
    accepted <==> {
        &&& same_bytes(plan.format@, b"runtime-ledger-plan-v1"@)
        &&& same_bytes(plan.admission@, b"import_held"@)
        &&& same_bytes(plan.writer_exclusion@, b"unproved"@)
        &&& same_bytes(plan.observed_digest@, expected)
    }
}

pub open spec fn seal_plan_origin_rule(plan: PlanOrigin<'_>, local: PlanOrigin<'_>, accepted: bool) -> bool {
    accepted <==> {
        &&& plan.generation == local.generation
        &&& same_bytes(plan.sandbox@, local.sandbox@)
        &&& match (plan.home, local.home) {
            (None, None) => true,
            (Some(a), Some(b)) => same_bytes(a@, b@),
            _ => false,
        }
    }
}

pub open spec fn seal_plan_paths_rule(plan: PlanPaths<'_>, local: PlanPaths<'_>, accepted: bool) -> bool {
    accepted <==> descriptor_path_rule(plan.home@, local.home@)
        && descriptor_path_rule(plan.state@, local.state@)
        && descriptor_path_rule(plan.transfer@, local.transfer@)
}

pub open spec fn seal_inventory_rule(
    digest: Seq<u8>, count: usize, expected_digest: Seq<u8>, expected_count: usize, accepted: bool,
) -> bool {
    accepted <==> count == expected_count && same_bytes(digest, expected_digest)
}

pub open spec fn seal_directory_count_rule(names: usize, records: usize, accepted: bool) -> bool {
    accepted <==> names == records as int + 2
}

pub open spec fn seal_metadata_names_rule(plan: Seq<u8>, seal: Seq<u8>, accepted: bool) -> bool {
    accepted <==> same_bytes(plan, b"plan.json"@) && same_bytes(seal, b"sealed.json"@)
}

pub open spec fn seal_directory_privacy_rule(uid: u32, owner: u32, mode: u32, accepted: bool) -> bool {
    accepted <==> uid == owner && mode & 63u32 == 0
}


pub open spec fn seal_record_name_rule(index: usize, name: Seq<u8>, accepted: bool) -> bool {
    accepted <==> {
        &&& name.len() == 15
        &&& matches_at(name, b".record"@, 8)
        &&& forall|i: int| 0 <= i < 8 ==> decimal_digit(#[trigger] name[i])
        &&& decimal_prefix(name, 8) == index
    }
}

}
