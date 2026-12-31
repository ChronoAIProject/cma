verus! {

pub open spec fn retirement_page_mode_rule(
    limit: u16, maximum: u16, cursor_current: bool, buckets_empty: bool, result: RetirementPageMode,
) -> bool {
    let request_valid = 1 <= limit <= maximum && cursor_current;
    &&& (result is Invalid <==> !request_valid)
    &&& (result is Empty <==> request_valid && buckets_empty)
    &&& (result is Scan <==> request_valid && !buckets_empty)
}

pub open spec fn retirement_page_key_rule(
    after: Option<&str>, result: RetirementPageKey<'_>,
) -> bool {
    &&& (result is StringId <==> after is None)
    &&& (result matches RetirementPageKey::After(id) ==>
        (after matches Some(last_scanned) && id@ == last_scanned@))
}

pub open spec fn retirement_page_checkpoint_rule(scanned: u16, limit: u16, result: bool) -> bool {
    result <==> (limit as int - scanned as int == 0)
}

}
