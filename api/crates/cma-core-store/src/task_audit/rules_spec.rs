verus! {
    pub open spec fn audit_selection_input_rule(bytes: usize, allowed: bool) -> bool {
        allowed <==> bytes <= 512
    }

    pub open spec fn audit_timestamp_rule(seconds: u64, supplied: &str, rendered: &str, selection: Option<u64>) -> bool {
        (supplied@ == rendered@ ==> selection == Some(seconds))
            && (supplied@ != rendered@ ==> selection.is_none())
    }

    pub open spec fn audit_bounds_rule(
        from: u64, to: Option<u64>, overdue_seconds: u64, observed: u64, bounds: AuditBounds,
    ) -> bool {
        let valid = (to.is_none() || to.unwrap() > from) && 60 <= overdue_seconds <= 604_800;
        match bounds {
            AuditBounds::Invalid => !valid,
            AuditBounds::NotStarted => valid && observed < from,
            AuditBounds::Read { from: lower, through } =>
                valid && from <= observed && lower == from && through <= observed
                    && (to.is_none() || through <= to.unwrap())
                    && (through == observed || to.is_some() && through == to.unwrap()),
        }
    }
}
