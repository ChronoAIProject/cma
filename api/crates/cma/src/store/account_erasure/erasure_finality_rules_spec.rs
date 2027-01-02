verus! {

pub open spec fn account_issuer_revoke_rule(refusal: Option<u16>, acknowledged: bool) -> bool {
    acknowledged <==> (refusal == Some(404u16) || refusal == Some(409u16))
}

pub open spec fn account_credential_step_rule(clear: bool, account_scope: bool, action: CredentialStep) -> bool {
    &&& (action is RevokeAndWait) == !clear
    &&& (action is Complete) == (clear && account_scope)
    &&& (action is RetainSandbox) == (clear && !account_scope)
}

pub open spec fn account_object_page_rule<Cursor>(
    keys: usize, next: Option<Cursor>, page: ObjectPage<Cursor>,
) -> bool {
    match page {
        ObjectPage::Objects => keys > 0,
        ObjectPage::Continue(cursor) => keys == 0 && next == Some(cursor),
        ObjectPage::Complete => keys == 0 && next.is_none(),
    }
}

pub open spec fn account_object_delete_rule(supported: bool, allowed: bool) -> bool {
    allowed <==> supported
}

pub open spec fn account_gateway_total_rule(connections: u64, channels: u64, total: Option<u64>) -> bool {
    let sum = connections as int + channels as int;
    match total {
        Some(value) => value as int == sum,
        None => sum > u64::MAX,
    }
}

}
