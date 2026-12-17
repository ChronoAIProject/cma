use super::{
    operator_client::{self, Config, Target},
    operator_http::{self, Command},
    unresolved::{Binding, Request},
};
fn parse(args: &[&str]) -> Result<(Command, Option<Target>), &'static str> {
    let mut action = match args.first().copied() {
        Some("--replica-list-unresolved") => "list",
        Some("--replica-abandonment-audit") => "audit",
        Some("--replica-abandon-unknown") => "",
        Some("--replica-drain") => "drain",
        _ => return Err("invalid replica command"),
    };
    let mut values = std::collections::BTreeMap::new();
    let mut at = 1;
    while at < args.len() {
        if matches!(args[at], "--dry-run" | "--apply") {
            if !action.is_empty() {
                return Err("choose one operator mode");
            }
            action = if args[at] == "--apply" {
                "apply"
            } else {
                "dry_run"
            };
            at += 1;
        } else {
            let value = args.get(at + 1).ok_or("missing operator argument")?;
            if values.insert(args[at], *value).is_some() {
                return Err("duplicate operator argument");
            }
            at += 2;
        }
    }
    let target = values
        .remove("--target-url")
        .map(Target::parse)
        .transpose()?;
    let audit = if action == "audit" {
        Some(
            values
                .remove("--request-id")
                .ok_or("request-id required")?
                .to_owned(),
        )
    } else {
        None
    };
    let request = if matches!(action, "dry_run" | "apply") {
        let request = Request {
            binding: Binding {
                partition: values
                    .remove("--partition")
                    .ok_or("partition required")?
                    .into(),
                head_work: values
                    .remove("--head-work")
                    .ok_or("head-work required")?
                    .into(),
                head_version: values
                    .remove("--head-version")
                    .ok_or("head-version required")?
                    .parse()
                    .map_err(|_| "invalid head-version")?,
            },
            request_id: values
                .remove("--request-id")
                .ok_or("request-id required")?
                .into(),
            reason: values.remove("--reason").ok_or("reason required")?.into(),
            plan_digest: values.remove("--plan-digest").map(str::to_owned),
        };
        if action == "apply" && request.plan_digest.is_none() {
            return Err("plan-digest required for apply");
        }
        Some(request)
    } else {
        None
    };
    if action.is_empty() || !values.is_empty() {
        return Err("unknown or missing operator argument");
    }
    Ok((
        Command {
            action: action.into(),
            request,
            audit,
        },
        target,
    ))
}
pub fn valid_args(args: &[&str]) -> bool {
    parse(args).is_ok()
}
pub async fn run(args: &[&str]) -> Result<(), &'static str> {
    let (command, target) = parse(args)?;
    if command.action == "drain" {
        return super::drain_cli::run_with_target(target).await;
    }
    let config = Config::from_env(target)?;
    let body = serde_json::to_vec(&command).map_err(|_| "invalid operator body")?;
    let response = config
        .request(&operator_client::client()?, operator_http::PATH, body)
        .await?
        .send()
        .await
        .map_err(|_| "operator result uncertain; inspect the same request-id")?;
    let status = response.status();
    let value: serde_json::Value = response
        .json()
        .await
        .map_err(|_| "operator result unavailable")?;
    println!(
        "{}",
        serde_json::to_string_pretty(&value).map_err(|_| "operator response invalid")?
    );
    if !status.is_success() {
        return Err(if value["code"] == "operator_outcome_uncertain" {
            "operator outcome uncertain; retrieve the audit using the same request-id"
        } else {
            "operator request refused"
        });
    }
    Ok(())
}

#[cfg(test)]
#[path = "operator_cli_tests.rs"]
mod tests;
