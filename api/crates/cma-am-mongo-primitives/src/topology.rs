//! Replica-set and server-version requirements shared by consistent readers.
use mongodb::{
    bson::{doc, Bson, Document},
    Database,
};

const SNAPSHOT_READ_MIN_WIRE_VERSION: i64 = 13;

pub enum TopologyError {
    Query(mongodb::error::Error),
    Unsupported(String),
}

pub async fn require_transaction_topology(database: &Database) -> Result<(), TopologyError> {
    let reply = database
        .run_command(doc! { "hello": 1_i32 })
        .await
        .map_err(TopologyError::Query)?;
    validate_transaction_server(&reply).map_err(TopologyError::Unsupported)
}

fn validate_transaction_server(reply: &Document) -> Result<(), String> {
    if reply.get_str("setName").is_err()
        && !matches!(reply.get_str("msg"), Ok(message) if message == "isdbgrid")
    {
        return Err("sandbox-model transactions require a replica set or mongos".into());
    }
    let max_wire_version = match reply.get("maxWireVersion") {
        Some(Bson::Int32(version)) => i64::from(*version),
        Some(Bson::Int64(version)) => *version,
        _ => {
            return Err("MongoDB did not report a usable maxWireVersion".into());
        }
    };
    if max_wire_version < SNAPSHOT_READ_MIN_WIRE_VERSION {
        return Err(format!(
            "snapshot reads require MongoDB 5.0 or later (maxWireVersion >= {SNAPSHOT_READ_MIN_WIRE_VERSION}); server reported {max_wire_version}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transaction_server_requires_topology_and_snapshot_support() {
        assert!(
            validate_transaction_server(&doc! { "setName": "rs0", "maxWireVersion": 13_i32 })
                .is_ok()
        );
        assert!(
            validate_transaction_server(&doc! { "msg": "isdbgrid", "maxWireVersion": 25_i64 })
                .is_ok()
        );

        let standalone =
            validate_transaction_server(&doc! { "maxWireVersion": 25_i32 }).unwrap_err();
        assert!(standalone.contains("replica set or mongos"));
        let old = validate_transaction_server(&doc! { "setName": "rs0", "maxWireVersion": 12_i32 })
            .unwrap_err();
        assert!(old.contains("MongoDB 5.0 or later"));
        let missing = validate_transaction_server(&doc! { "setName": "rs0" }).unwrap_err();
        assert!(missing.contains("maxWireVersion"));
    }

    #[test]
    fn topology_rules_and_errors_preserve_precedence() {
        const STANDALONE: &str = "sandbox-model transactions require a replica set or mongos";
        const MISSING_WIRE: &str = "MongoDB did not report a usable maxWireVersion";

        for reply in [
            doc! { "setName": "rs0", "maxWireVersion": 13_i32 },
            doc! { "setName": "rs0", "maxWireVersion": 13_i64 },
            doc! { "setName": "", "maxWireVersion": 13_i32 },
            doc! { "setName": " \u{03b2} ", "msg": ["isdbgrid"], "maxWireVersion": 13_i64 },
            doc! { "setName": "rs0", "msg": "other", "maxWireVersion": i32::MAX },
            doc! { "setName": "rs0", "msg": false, "maxWireVersion": i64::MAX },
            doc! { "setName": "rs0", "msg": "isdbgrid", "maxWireVersion": 21_i32 },
            doc! { "msg": "isdbgrid", "maxWireVersion": 13_i32 },
            doc! { "msg": "isdbgrid", "maxWireVersion": 25_i64 },
            doc! { "msg": "isdbgrid", "maxWireVersion": i32::MAX },
            doc! { "msg": "isdbgrid", "maxWireVersion": i64::MAX },
            doc! { "setName": Bson::Null, "msg": "isdbgrid", "maxWireVersion": 13_i64 },
            doc! { "setName": 1_i32, "msg": "isdbgrid", "maxWireVersion": 13_i32 },
        ] {
            assert_eq!(validate_transaction_server(&reply), Ok(()));
        }

        for reply in [
            doc! {},
            doc! { "maxWireVersion": 25_i32 },
            doc! { "maxWireVersion": 12_i32 },
            doc! { "maxWireVersion": "bad" },
            doc! { "setName": Bson::Null, "maxWireVersion": 25_i32 },
            doc! { "setName": 1_i32 },
            doc! { "setName": 1_i32, "maxWireVersion": 25_i32 },
            doc! { "setName": true, "maxWireVersion": 25_i32 },
            doc! { "setName": doc! {}, "maxWireVersion": 25_i32 },
            doc! { "set_name": "rs0", "maxWireVersion": 25_i32 },
            doc! { "setname": "rs0", "maxWireVersion": 25_i32 },
            doc! { "msg": "ISDBGRID", "maxWireVersion": 12_i32 },
            doc! { "msg": "ISDBGRID", "maxWireVersion": 25_i32 },
            doc! { "msg": " isdbgrid ", "maxWireVersion": 25_i32 },
            doc! { "msg": "isdbgrid ", "maxWireVersion": 25_i32 },
            doc! { "msg": " isdbgrid", "maxWireVersion": 25_i32 },
            doc! { "msg": "isdbgrid\0", "maxWireVersion": 13_i64 },
            doc! { "msg": "isdbgr\u{0456}d", "maxWireVersion": 13_i64 },
            doc! { "msg": ["isdbgrid"], "maxWireVersion": 13_i64 },
            doc! { "msg": 1_i32, "maxWireVersion": 25_i32 },
            doc! { "msg": Bson::Null, "maxWireVersion": 25_i32 },
        ] {
            assert_eq!(
                validate_transaction_server(&reply),
                Err(STANDALONE.to_string())
            );
        }

        for base in [
            doc! { "setName": "rs0" },
            doc! { "setName": "" },
            doc! { "msg": "isdbgrid" },
            doc! { "setName": "", "msg": "isdbgrid", "max_wire_version": 27_i32 },
        ] {
            assert_eq!(
                validate_transaction_server(&base),
                Err(MISSING_WIRE.to_string())
            );
            let mut wrong_key = base.clone();
            wrong_key.insert("max_wire_version", 13_i32);
            assert_eq!(
                validate_transaction_server(&wrong_key),
                Err(MISSING_WIRE.to_string())
            );
            for invalid in [
                Bson::Null,
                Bson::Boolean(true),
                Bson::Double(13.0),
                Bson::String("13".into()),
                Bson::Document(doc! {}),
                Bson::Array(vec![Bson::Int32(13)]),
            ] {
                let mut reply = base.clone();
                reply.insert("maxWireVersion", invalid);
                assert_eq!(
                    validate_transaction_server(&reply),
                    Err(MISSING_WIRE.to_string())
                );
            }
            for (wire, expected_reported) in [
                (Bson::Int32(12), "12".to_string()),
                (Bson::Int64(12), "12".to_string()),
                (Bson::Int32(0), "0".to_string()),
                (Bson::Int32(-1), "-1".to_string()),
                (Bson::Int32(i32::MIN), i32::MIN.to_string()),
                (Bson::Int64(i64::MIN), i64::MIN.to_string()),
            ] {
                let mut reply = base.clone();
                reply.insert("maxWireVersion", wire);
                assert_eq!(
                    validate_transaction_server(&reply),
                    Err(format!(
                        "snapshot reads require MongoDB 5.0 or later (maxWireVersion >= 13); server reported {expected_reported}"
                    ))
                );
            }
        }
    }
}
