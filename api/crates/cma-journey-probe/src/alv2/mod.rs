use std::{ffi::OsString, path::Path};

mod gate;

const QUALIFY_USAGE: &str =
    "usage: cma-journey-probe qualify LANE [--row ROW | --all] --evidence-dir DIR";
const VERIFY_USAGE: &str = "usage: cma-journey-probe qualify-verify DIR";

pub(crate) fn dispatch(args: &[OsString]) -> Option<Result<(), &'static str>> {
    let (command, rest) = args.split_first()?;
    match command.to_str()? {
        "qualify" => Some(qualify(rest)),
        "qualify-verify" => Some(verify(rest)),
        _ => None,
    }
}

fn qualify(args: &[OsString]) -> Result<(), &'static str> {
    let (lane, scope, evidence) = match args {
        [lane, all, flag, directory] if all == "--all" && flag == "--evidence-dir" => {
            (Path::new(lane), gate::Scope::All, Path::new(directory))
        }
        [lane, row, id, flag, directory] if row == "--row" && flag == "--evidence-dir" => {
            let id = id.to_str().ok_or("invalid qualification row")?;
            let row = gate::row(id).ok_or("unknown qualification row")?;
            (Path::new(lane), gate::Scope::Row(row), Path::new(directory))
        }
        _ => return Err(QUALIFY_USAGE),
    };
    gate::plan(lane, scope, evidence)
}

fn verify(args: &[OsString]) -> Result<(), &'static str> {
    match args {
        [directory] if !directory.is_empty() => gate::verify(Path::new(directory)),
        _ => Err(VERIFY_USAGE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invoke(args: &[&str]) -> Option<Result<(), &'static str>> {
        dispatch(&args.iter().map(OsString::from).collect::<Vec<_>>())
    }

    #[test]
    fn finite_commands_own_only_their_arguments() {
        for command in ["serve", "init", "export", "fixture"] {
            assert!(invoke(&[command, "config"]).is_none());
        }
        assert_eq!(invoke(&["qualify"]), Some(Err(QUALIFY_USAGE)));
        assert_eq!(
            invoke(&["qualify-verify", "dir", "extra"]),
            Some(Err(VERIFY_USAGE))
        );
        assert_eq!(
            invoke(&[
                "qualify",
                "lane.json",
                "--row",
                "8.1-1",
                "--evidence-dir",
                "bundle"
            ]),
            Some(Err("unknown qualification row"))
        );
    }
}
