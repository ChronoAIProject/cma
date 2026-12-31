verus! {

pub open spec fn promotable_input_rule(
    editable: bool, ordinary: bool, startup: bool, accepts_task: bool, promotable: bool,
) -> bool {
    promotable <==> ordinary && editable && !(startup || accepts_task)
}

pub open spec fn queued_promotion_rule(promotion: QueuedPromotion, valid: bool) -> bool {
    let next = promotion.revision as int == promotion.expected + 1;
    let edited_later = promotion.edited is Some && promotion.edited->Some_0 > promotion.expected;
    valid <==> promotion.version == 1 && next && !edited_later && promotion.named && promotion.distinct
        && promotion.same_actor && promotion.cancelled_unstarted
}

}
