use cma_runtime_wire::home_request_equality::{volume_receipt_equal, volume_request_equal};

verus! {

pub open spec fn migration_home_equality_rule<Request: RetainedHomeRequest>(
    left: &HomeVolumeAttachment<Request>, right: &HomeVolumeAttachment<Request>, result: bool,
) -> bool {
    result == (volume_request_equal(&left.request, &right.request)
        && volume_receipt_equal(&left.receipt, &right.receipt))
}

}
