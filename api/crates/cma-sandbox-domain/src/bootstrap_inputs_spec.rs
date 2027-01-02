verus! {

pub open spec fn provisioning_execution_valid_result(command: u64, total: u64, depth: u32, result: bool) -> bool {
    result <==> 1 <= command <= 600 && command <= total <= 1_800 && 1 <= depth <= 1_000
}

pub open spec fn home_attachment_receipt_result<T>(released: bool, receipt: Option<T>, result: Option<T>) -> bool {
    &&& (released ==> result is None)
    &&& (!released ==> result == receipt)
}

}
