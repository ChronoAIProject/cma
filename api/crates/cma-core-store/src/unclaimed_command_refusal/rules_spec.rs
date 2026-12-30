verus! {
    pub open spec fn revive_custody_rule(admitted: bool, revive: bool, result: bool) -> bool {
        !result <==> (!admitted || !revive)
    }

    pub open spec fn refusal_identity_rule(same_receipt: bool, expected: ExpectedKey, stored: StoredKey, result: bool) -> bool {
        !result <==> (!same_receipt || stored.0@ != expected.0@)
    }

    pub open spec fn refusal_writes_rule(steps: (RefusalWrite, RefusalWrite, RefusalWrite)) -> bool {
        steps.0 == RefusalWrite::Parent && steps.1 == RefusalWrite::Source
            && steps.2 == RefusalWrite::ReleaseBudget
    }
}
