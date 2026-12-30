use super::{validate_parent, Plan};
use std::path::PathBuf;

const PLAN: &str = "--qualification-plan";
const SOCKET: &str = "--qualification-control-socket";
const USAGE: &str = "usage: cma --qualification-plan PLAN --qualification-control-socket SOCKET";

/// Parse explicit local qualification startup flags and open the build-bound plan.
// formal: open — Enter qualification only for explicit flags. The full result also depends on local plan and socket I/O. | parse
pub fn startup_options(
    arguments: &[String],
    build: Option<&str>,
) -> Option<Result<(Plan, PathBuf), &'static str>> {
    if !arguments
        .iter()
        .any(|argument| matches!(argument.as_str(), PLAN | SOCKET))
    {
        return None;
    }
    Some(parse(arguments, build))
}

fn parse(arguments: &[String], build: Option<&str>) -> Result<(Plan, PathBuf), &'static str> {
    let [first, first_value, second, second_value] = arguments else {
        return Err(USAGE);
    };
    let (plan, socket) = match (first.as_str(), second.as_str()) {
        (PLAN, SOCKET) => (first_value, second_value),
        (SOCKET, PLAN) => (second_value, first_value),
        _ => return Err(USAGE),
    };
    let plan = PathBuf::from(plan);
    let socket = PathBuf::from(socket);
    if !plan.is_absolute() || !socket.is_absolute() {
        return Err(USAGE);
    }
    validate_parent(&socket).map_err(|_| "qualification socket directory refused")?;
    let build = build.ok_or("qualification build identity missing")?;
    let plan = Plan::open(&plan, build).map_err(|_| "qualification plan refused")?;
    Ok((plan, socket))
}
