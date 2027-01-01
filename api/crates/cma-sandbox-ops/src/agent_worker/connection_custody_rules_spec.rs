verus! {

pub open spec fn connection_custody_rule<Deadline>(
    skip: bool, foreign: Option<Deadline>, park: Option<bool>, route: ConnectionCustody<Deadline>,
) -> bool {
    match route {
        ConnectionCustody::Skip => skip,
        ConnectionCustody::Foreign(deadline) => !skip && foreign == Some(deadline),
        ConnectionCustody::ReadPark => !skip && foreign is None && park is None,
        ConnectionCustody::Parked => !skip && foreign is None && park == Some(true),
        ConnectionCustody::Acquire => !skip && foreign is None && park == Some(false),
    }
}

}
