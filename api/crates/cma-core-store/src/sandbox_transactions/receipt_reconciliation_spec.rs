verus! {

pub open spec fn receipt_reconciles_rule(readback: ReceiptReadback, confirmed: bool) -> bool {
    match readback {
        ReceiptReadback::Create { children_match, event_stored } =>
            confirmed <==> children_match && event_stored,
        ReceiptReadback::SaveSandbox { repair_matches, revival_matches, sandbox_matches, event_stored } =>
            confirmed <==> repair_matches && revival_matches && sandbox_matches && event_stored,
        ReceiptReadback::SaveWorkspace { workspace_matches, event_stored, retirement_matches } =>
            confirmed <==> workspace_matches && event_stored && (retirement_matches is None || retirement_matches == Some(true)),
    }
}

}
