mod tests {
    use std::path::PathBuf;

    use cma_platform::profiles::{EnvironmentVariable, PublicValueScanError, PublicValueScanner};
    use cma_platform::secret_scanner::{GitleaksScanner, REDACTED};

    /// The scanner a test was given in the image's place.
    fn pinned() -> GitleaksScanner {
        let executable = PathBuf::from(
            std::env::var_os("CMA_TEST_GITLEAKS").expect("CMA_TEST_GITLEAKS is required"),
        );
        GitleaksScanner::new(executable)
    }

    fn variable(name: &str, value: &str) -> EnvironmentVariable {
        EnvironmentVariable {
            name: name.into(),
            value: value.into(),
        }
    }

    #[tokio::test]
    #[ignore = "requires checksum-verified gitleaks 8.30.1 at CMA_TEST_GITLEAKS"]
    async fn pinned_engine_detects_complete_rules_beyond_prefix_markers() {
        let scanner = pinned();
        scanner
            .scan(&[
                variable("PROJECT_MODE", "development"),
                variable("PUBLIC_ORIGIN", "https://example.test"),
            ])
            .await
            .unwrap();
        let alphabet = "aB3dE6gH9jK2mN5pQ8sT1vW4yZ7cF0iL";
        let npm = format!(
            "npm_{}",
            alphabet.chars().cycle().take(36).collect::<String>()
        );
        let generic = alphabet.chars().cycle().take(40).collect::<String>();
        for value in [npm, generic] {
            let result = scanner.scan(&[variable("SERVICE_API_KEY", &value)]).await;
            assert_eq!(
                result,
                Err(PublicValueScanError::Secret {
                    variable: "SERVICE_API_KEY".into()
                })
            );
            assert!(!format!("{result:?}").contains(&value));
        }
        let bypass = ["# gitleaks:", "allow"].concat();
        let value = format!(
            "{} {bypass}",
            alphabet.chars().cycle().take(40).collect::<String>()
        );
        assert_eq!(
            scanner.scan(&[variable("SERVICE_API_KEY", &value)]).await,
            Err(PublicValueScanError::Secret {
                variable: "SERVICE_API_KEY".into()
            })
        );
    }

    mod redaction {
        use super::*;

        #[tokio::test]
        #[ignore = "requires checksum-verified gitleaks 8.30.1 at CMA_TEST_GITLEAKS"]
        async fn pinned_engine_takes_what_it_finds_out_of_long_and_many_lined_text() {
            let scanner = pinned();
            let alphabet = "aB3dE6gH9jK2mN5pQ8sT1vW4yZ7cF0iL";
            let body: String = alphabet.chars().cycle().take(36).collect();
            let planted = format!("npm_{body}");
            let plain = "The build passes.\nNothing to report.";
            assert_eq!(scanner.redacted(plain).await.as_deref(), Some(plain));

            // On a line of its own, twice, between other lines, and after a line
            // ending of the other kind.
            let text = format!("Summary\r\ntoken: {planted}\nmore\n\nagain {planted} here\n");
            let clean = scanner.redacted(&text).await.unwrap();
            assert!(!clean.contains(&body) && clean.matches(REDACTED).count() == 2);
            assert!(clean.starts_with("Summary\r\n") && clean.ends_with(" here\n"));

            // At the end of one line far longer than the scanner's columns are
            // right for, and deep in a text of many lines.
            let long = format!("{} {planted}", "word ".repeat(60_000));
            let clean = scanner.redacted(&long).await.unwrap();
            assert!(!clean.contains(&body) && clean.ends_with(REDACTED));
            let deep = format!(
                "{}key {planted}\n{}",
                "line\n".repeat(40_000),
                "line\n".repeat(40_000)
            );
            let clean = scanner.redacted(&deep).await.unwrap();
            assert!(!clean.contains(&body) && clean.matches(REDACTED).count() == 1);
            assert_eq!(clean.lines().count(), 80_001);
        }
    }
}
