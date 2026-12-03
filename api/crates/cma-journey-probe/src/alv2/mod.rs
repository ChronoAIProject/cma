use std::{ffi::OsString, path::Path};

pub(crate) mod client;
pub(crate) mod config;
pub(crate) mod create;
pub(crate) mod evidence;
mod gate;
pub(crate) mod idempotency;
pub(crate) mod multireplica;
pub(crate) mod operator;
pub(crate) mod reconcile;
pub(crate) mod sandbox;
pub(crate) mod types;
pub(crate) mod workspace_agent;

const QUALIFY_USAGE: &str =
    "usage: cma-journey-probe qualify LANE [--row ROW | --all] --evidence-dir DIR";
const VERIFY_USAGE: &str = "usage: cma-journey-probe qualify-verify DIR";

pub(crate) async fn dispatch(args: &[OsString]) -> Option<Result<(), &'static str>> {
    let (command, rest) = args.split_first()?;
    match command.to_str()? {
        "qualify" => Some(qualify(rest).await),
        "qualify-verify" => Some(verify(rest)),
        _ => None,
    }
}

async fn qualify(args: &[OsString]) -> Result<(), &'static str> {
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
    gate::plan(lane, &scope, evidence)?;
    gate::execute(lane, scope, evidence).await.map_err(|error| {
        tracing::error!(reason = %error, "qualification execution failed");
        "qualification execution could not complete"
    })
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

    async fn invoke(args: &[&str]) -> Option<Result<(), &'static str>> {
        dispatch(&args.iter().map(OsString::from).collect::<Vec<_>>()).await
    }

    #[tokio::test]
    async fn finite_commands_own_only_their_arguments() {
        for command in ["serve", "init", "export", "fixture"] {
            assert!(invoke(&[command, "config"]).await.is_none());
        }
        assert_eq!(invoke(&["qualify"]).await, Some(Err(QUALIFY_USAGE)));
        assert_eq!(
            invoke(&["qualify-verify", "dir", "extra"]).await,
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
            ])
            .await,
            Some(Err("unknown qualification row"))
        );
    }
}
