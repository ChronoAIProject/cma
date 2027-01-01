use cma_usage::inventory_driver_rules::{
    inventory_limits_admitted, inventory_scope_matches, inventory_unresolved_count, InventoryLimits,
};

#[test]
fn inventory_checks_exact_limits_scope_and_receipt_counts() {
    let maximum = InventoryLimits {
        page_size: 128,
        rows: 100_000,
        pages: 4096,
        source_bytes: 64 * 1024 * 1024,
        output_bytes: 16 * 1024 * 1024,
        timeout_ns: 60_000_000_000,
    };
    assert!(inventory_limits_admitted(&maximum));
    assert!(!inventory_limits_admitted(&InventoryLimits {
        page_size: 0,
        ..maximum
    }));
    assert!(!inventory_limits_admitted(&InventoryLimits {
        timeout_ns: 60_000_000_001,
        ..maximum
    }));
    assert!(inventory_scope_matches("first", "first"));
    assert!(!inventory_scope_matches("first", "other"));
    assert_eq!(inventory_unresolved_count(3, 2), Some(1));
    assert_eq!(inventory_unresolved_count(2, 3), None);
}

#[cfg(all(feature = "reporting", unix))]
mod filesystem {
    use cma_usage::budget_inventory::{
        cli::{self, ConnectionConfiguration, FilePorts},
        CompleteInventory, InventoryScope, ObservationPorts, ReadPorts, Result,
    };
    use mongodb::Database;
    use std::{
        collections::BTreeMap,
        fs::{self, OpenOptions},
        io::Write,
        os::unix::fs::{symlink, OpenOptionsExt, PermissionsExt},
        path::{Path, PathBuf},
    };

    const CONFIGURATION_REACHED: &str = "fixture_configuration_reached";
    const OUTPUT: &str = "turn_inventory_private_new_file_required";

    struct Directory(PathBuf);

    impl Directory {
        fn create() -> Self {
            let path = std::env::temp_dir().join(format!("inventory-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            Self(path.canonicalize().unwrap())
        }
    }

    impl Drop for Directory {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn require_parent(path: &Path) -> Result<()> {
        if path.is_absolute() && path.file_name().is_some() {
            Ok(())
        } else {
            Err(OUTPUT)
        }
    }

    fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .and_then(|mut file| file.write_all(bytes))
            .map_err(|_| OUTPUT)
    }

    const FILES: FilePorts = FilePorts {
        require_parent,
        publish,
    };

    struct NoDatabase;

    #[async_trait::async_trait]
    impl InventoryScope for NoDatabase {
        async fn verify(&self, _: &Database) -> Result<()> {
            panic!("configuration did not supply a database")
        }

        async fn scope(&self, _: &Database) -> Result<String> {
            panic!("configuration did not supply a database")
        }
    }

    fn configuration() -> Result<ConnectionConfiguration> {
        Err(CONFIGURATION_REACHED)
    }

    #[tokio::test]
    async fn inventory_command_checks_arguments_and_destination_before_configuration() {
        let fixture = Directory::create();
        let path = fixture.0.join("receipt");
        let path_arg = path.to_str().unwrap();
        let arguments = |values: &[&str]| {
            values
                .iter()
                .map(|value| (*value).to_owned())
                .collect::<Vec<_>>()
        };
        let run = async |arguments: Vec<String>| {
            cli::command(
                &arguments,
                configuration,
                FILES,
                ObservationPorts {
                    authority: &NoDatabase,
                    now: || panic!("configuration did not supply a database"),
                    read: ReadPorts {
                        decode_parent: |_| panic!("configuration did not supply a database"),
                        decode_agent: |_| panic!("configuration did not supply a database"),
                        quarantine_field: "fixture",
                        after_page: None,
                    },
                },
            )
            .await
        };
        assert!(cli::is_command(&arguments(&[
            "other",
            "--turn-budget-inventory-copy"
        ])));
        assert!(!cli::is_command(&arguments(&["--turn-budget", "other"])));
        assert_eq!(
            run(arguments(&["--turn-budget-inventory-copy", path_arg])).await,
            Err("turn_inventory_usage")
        );
        assert_eq!(
            run(arguments(&["--turn-budget-inventory", path_arg, "extra"])).await,
            Err("turn_inventory_usage")
        );
        assert_eq!(
            run(arguments(&["--turn-budget-inventory", "relative"])).await,
            Err(OUTPUT)
        );
        assert_eq!(
            run(arguments(&["--turn-budget-inventory", path_arg])).await,
            Err(CONFIGURATION_REACHED)
        );
        symlink(fixture.0.join("absent"), &path).unwrap();
        assert_eq!(
            run(arguments(&["--turn-budget-inventory", path_arg])).await,
            Err(OUTPUT)
        );
    }

    #[test]
    fn inventory_publisher_requires_exact_bytes_and_create_only_destination() {
        let fixture = Directory::create();
        let artifact = CompleteInventory::new(b"private".to_vec(), 1, 0, BTreeMap::new()).unwrap();
        let path = fixture.0.join("receipt");
        let receipt = cli::publish(&path, &artifact, FILES).unwrap();
        assert_eq!(fs::read(&path).unwrap(), artifact.bytes());
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(!receipt.contains("\"private\""));
        assert_eq!(cli::publish(&path, &artifact, FILES), Err(OUTPUT));
        let different = FilePorts {
            publish: |path, _| publish(path, b"changed"),
            ..FILES
        };
        assert_eq!(
            cli::publish(&fixture.0.join("changed"), &artifact, different),
            Err(OUTPUT)
        );
    }
}
