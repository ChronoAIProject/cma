verus! {
    pub open spec fn settled_readback_rule(
        terminal: bool, revision: u64, expected_revision: u64, receipt_matches: bool, dispatch_matches: bool,
    ) -> bool {
        !(revision < expected_revision || !terminal || !receipt_matches || !dispatch_matches)
    }

    pub open spec fn settled_readback_order_rule(command_id: &str, result: (CausalSession, PrimaryMajorityRead)) -> bool {
        result.1.command_id@ == command_id@
    }
}
