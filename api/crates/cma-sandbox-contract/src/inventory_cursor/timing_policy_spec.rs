verus! {

pub open spec fn inventory_child_status_rule(observation: ChildObservation, elapsed_nanos: u128, result: &str) -> bool {
    result@ == match observation {
        ChildObservation::Pending => if elapsed_nanos < 5_000_000_000 { "cancelled"@ } else { "deadline"@ },
        ChildObservation::Returned(true) => "complete"@,
        ChildObservation::Returned(false) => "unavailable"@,
        ChildObservation::TimedOut => "deadline"@,
    }
}

}
