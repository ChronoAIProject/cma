use vstd::prelude::proof;

verus! {

pub open spec fn launch_home_operator_result<T>(
    reservation: &LaunchHomeReservation<T>, result: bool,
) -> bool {
    result == (reservation is Reused)
}

pub open spec fn launch_home_pending_result<T>(
    reservation: &LaunchHomeReservation<T>, result: bool,
) -> bool {
    !result == (reservation is Legacy)
}

pub open spec fn classify_launch_home_result<T>(
    launch: T, owner: &str, recorded: Option<&str>, state: Option<&str>,
    result: Option<LaunchHomeReservation<T>>,
) -> bool {
    let owns = recorded is Some && recorded->0@ == owner@;
    let reserved = state is Some && state->0@ == "reserved"@;
    let reused = state is Some && state->0@ == "reused"@;
    &&& (result == Some(LaunchHomeReservation::Reserved(launch))) == (owns && reserved)
    &&& (result == Some(LaunchHomeReservation::Reused(launch))) == (owns && reused)
    &&& (result is None) == (!owns || (!reserved && !reused))
}

pub open spec fn launch_home_transfer_result<T>(
    reservation: &LaunchHomeReservation<T>, result: Option<LaunchHomeTransfer<T>>,
) -> bool {
    &&& (result is None) == (reservation is Legacy)
    &&& match reservation {
        LaunchHomeReservation::Legacy => true,
        LaunchHomeReservation::Reserved(launch) => {
            &&& result->0.launch == launch
            &&& result->0.state@ == "reserved"@
            &&& result->0.decrement
        },
        LaunchHomeReservation::Reused(launch) => {
            &&& result->0.launch == launch
            &&& result->0.state@ == "reused"@
            &&& !result->0.decrement
        },
    }
}

pub open spec fn launch_home_write_result<E>(matched: u64, refusal: E, result: Result<(), E>) -> bool {
    &&& (result == Ok(())) == (matched == 1)
    &&& (result == Err(refusal)) == (matched != 1)
}
pub open spec fn pending_launch_home_count_result<E, F>(
    decoded: Result<u64, E>, refusal: F, result: Result<u64, F>,
) -> bool {
    &&& decoded is Ok ==> result == Ok(decoded->Ok_0)
    &&& (result == Err(refusal)) == (decoded is Err)
}

}
