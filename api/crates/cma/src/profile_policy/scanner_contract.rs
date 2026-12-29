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
    }
}
