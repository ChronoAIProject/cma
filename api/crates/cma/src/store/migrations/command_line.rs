use super::command;

/// Keep CLI output and exit semantics separate from the API startup path.
pub(crate) async fn run_command_line(arguments: &[String]) {
    match command(arguments).await {
        Ok(result) => {
            println!("{result}");
            if ["verification_passed", "preflight_passed"]
                .into_iter()
                .any(|field| result.get(field).and_then(serde_json::Value::as_bool) == Some(false))
            {
                std::process::exit(1);
            }
        }
        Err(reason) => {
            eprintln!("migration refused: {reason}");
            std::process::exit(2);
        }
    }
}
