verus! {
    pub open spec fn writer_fences_hold_rule(
        settings: Option<bool>, execution: Option<bool>, trigger: Option<bool>, hold: bool,
    ) -> bool {
        hold == (settings != Some(false) && execution != Some(false) && trigger != Some(false))
    }

    pub open spec fn prompt_waits_rule(claimed: bool, prompt: bool, owner_ready: Option<bool>, waits: bool) -> bool {
        waits == (claimed && prompt && owner_ready == Some(false))
    }

    pub open spec fn reads_access_rule(fenced: bool, guarded: bool, reads: bool) -> bool {
        reads == (fenced && guarded)
    }

    pub open spec fn admission_parent_rule(guarded: bool, same: Option<bool>, source: ParentSource) -> bool {
        &&& source is Unguarded <==> !guarded
        &&& source is Access <==> guarded && same == Some(true)
    }

    pub open spec fn writer_proof_rule(
        settings: bool, execution: bool, claimed: bool, trigger: bool, proof: WriterProof,
    ) -> bool {
        &&& proof is Settings <==> settings
        &&& proof is Execution <==> !settings && execution
        &&& proof is Policy <==> !settings && !execution && claimed && !trigger
    }

    pub open spec fn policy_admits_rule(personal: Option<bool>, admits: bool) -> bool {
        admits == (personal != Some(false))
    }

    pub open spec fn asks_payer_rule(claimed: bool, interrupt: Option<bool>, delivery: bool, asks: bool) -> bool {
        asks == (!claimed && (interrupt == Some(true) ==> !delivery))
    }
}
