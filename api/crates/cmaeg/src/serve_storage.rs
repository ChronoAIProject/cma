//! Gateway-owned Mongo records and the portal browser session composition.
use crate::effective_config::{self as capture, registry};
use crate::startup::{Refusal, StartupCheck};
use crate::{
    auth, records, service_auth, Config, CMAEG_MONGODB_DATABASE, CMAEG_MONGODB_URI,
    CMAEG_NYXID_CLIENT_ID, CMAEG_NYXID_CLIENT_SECRET,
};
use cma_effective_config::Origin;
use cma_service_auth::mongodb_authority::MongoAuthorityMode;
use std::{env::VarError, sync::Arc};
type Error = Box<dyn std::error::Error + Send + Sync>;

pub(crate) struct Composition {
    pub records: Arc<records::RecordClient>,
    pub creator_auth: Arc<auth::CreatorAuthenticator>,
    pub browser: Option<cma_service_auth::NyxIdAuth>,
    pub mongo_options: Option<mongodb::options::ClientOptions>,
}

pub(crate) async fn sender_stop(
    config: &Config,
    records: &records::RecordClient,
) -> Result<Arc<crate::tools::SenderStopCoordinator>, Error> {
    Ok(Arc::new(
        crate::tools::SenderStopCoordinator::open(
            records.clone(),
            config.management.master_keys.clone(),
            &config.management.nyxid_base_url,
        )
        .await?,
    ))
}

pub(crate) fn mongo_authority() -> Result<MongoAuthorityMode, &'static str> {
    let input = capture::unicode(&registry::CMAEG_MONGODB_AUTHORITY_MODE);
    let source = capture::origin(&input);
    let mode = match input {
        Ok(value) => MongoAuthorityMode::parse(Some(&value)),
        Err(VarError::NotPresent) => MongoAuthorityMode::parse(None),
        Err(_) => Err("MongoDB authority mode must be valid UTF-8"),
    }?;
    let label = match mode {
        MongoAuthorityMode::Isolated => 0,
        MongoAuthorityMode::SharedSchema => 1,
    };
    capture::record(|recorder| {
        recorder.resolve_label(&registry::CMAEG_MONGODB_AUTHORITY_MODE, label, source)
    });
    Ok(mode)
}

fn gateway_database_configured() -> bool {
    capture::native(&registry::CMAEG_MONGODB_URI).is_some()
        || capture::native(&registry::CMAEG_MONGODB_DATABASE).is_some()
        || capture::native(&registry::CMAEG_MONGODB_AUTHORITY_MODE).is_some()
}

pub(crate) async fn compose(
    config: &Config,
    service_auth: service_auth::ServiceAuth,
) -> Result<Composition, Error> {
    let custody = crate::channels::mutation::enabled_from_env()?;
    let cancellation = crate::config::channel_cancel_create_enabled()?;
    let writer_floor_required = crate::config::channel_create_fence_required()?;
    if cancellation && !writer_floor_required {
        return Err(
            "Channel create cancellation requires the retained writer floor setting".into(),
        );
    }
    let retained_origins = crate::config::cma_record_origin_aliases()?;
    let owner_key_settings = crate::worker_credentials::config::Settings::from_env()?;
    let independent_store_enabled = gateway_database_configured()
        || capture::native(&registry::CMAEG_NYXID_CLIENT_ID).is_some()
        || capture::native(&registry::CMAEG_NYXID_CLIENT_SECRET).is_some();
    capture::resolved(
        &registry::MONGO_STORAGE,
        independent_store_enabled,
        Origin::Derived,
    );
    let mut owner_key_auth = false;
    if (owner_key_settings.tracking || owner_key_settings.owner_keys || writer_floor_required)
        && !independent_store_enabled
    {
        return Err("worker tracking, owner keys, and Channel create cancellation require Gateway-owned Mongo storage".into());
    }
    let (records, creator_auth, browser, mongo_options) = if independent_store_enabled {
        let mongo_uri =
            capture::protected(&registry::CMAEG_MONGODB_URI).check(CMAEG_MONGODB_URI)?;
        let database_name =
            capture::protected(&registry::CMAEG_MONGODB_DATABASE).check(CMAEG_MONGODB_DATABASE)?;
        let client_id =
            capture::protected(&registry::CMAEG_NYXID_CLIENT_ID).check(CMAEG_NYXID_CLIENT_ID)?;
        let client_secret = capture::protected(&registry::CMAEG_NYXID_CLIENT_SECRET)
            .check(CMAEG_NYXID_CLIENT_SECRET)?;
        let options = mongodb::options::ClientOptions::parse(mongo_uri)
            .await
            .check("parse CMAEG_MONGODB_URI")?;
        let mongo =
            mongodb::Client::with_options(options.clone()).check("open CMAEG_MONGODB_URI")?;
        let database_handle = mongo.database(&database_name);
        let authority = crate::serve_storage::mongo_authority().map_err(Refusal::reason)?;
        let database = records::mongo::MongoRecords::open_with_authority(
            database_handle.clone(),
            authority,
        )
        .await
        .check("verify base record store (CMAEG_MONGODB_DATABASE, CMAEG_MONGODB_AUTHORITY_MODE)")?;
        let service_identity = cma_service_auth::NyxIdAuth::new(
            &config.management.nyxid_base_url,
            cma_service_auth::Service::EventGateway,
            &client_id,
            client_secret,
        )?;
        let mut records = records::RecordClient::new(
            &config.management.cma_base_url,
            config.management.cma_service_token.as_str(),
        )?
        .with_retained_origins(&retained_origins)?
        .with_database(database)
        .with_channel_mutation_custody(custody);
        records = channel_create_authority(
            records,
            &database_handle,
            service_identity.issuer(),
            writer_floor_required,
            cancellation,
        )
        .await?;
        let records = Arc::new(records);
        let mut creator_auth = auth::CreatorAuthenticator::new(&config.management.nyxid_base_url)?
            .with_service(service_identity.clone());
        if owner_key_settings.owner_keys {
            let tracking = records
                .worker_credentials()
                .ok_or("owner keys require durable worker tracking")?;
            let cutover_id = owner_key_settings
                .cutover_id
                .ok_or("owner key cutover ID required")?;
            let verifier = cma_service_auth::ServiceKeyAuth::new(
                service_identity.clone(),
                owner_key_settings
                    .service_id
                    .as_deref()
                    .ok_or("owner key service UUID required")?,
            )?;
            let manager =
                crate::providers::WorkerClassifierClient::new(config, service_auth.clone())?;
            if owner_key_cutover_valid(tracking.history().as_ref(), &cutover_id).await? {
                owner_key_auth = true;
                creator_auth =
                    creator_auth.with_owner_keys(auth::owner_keys::OwnerKeyAuthenticator::new(
                        verifier,
                        tracking.history(),
                        Arc::new(manager),
                        cutover_id,
                    ));
            }
        }
        let creator_auth = Arc::new(creator_auth);
        (records, creator_auth, Some(service_identity), Some(options))
    } else {
        capture::conditional(&registry::CMAEG_MONGODB_URI);
        capture::conditional(&registry::CMAEG_MONGODB_DATABASE);
        capture::conditional(&registry::CMAEG_MONGODB_AUTHORITY_MODE);
        capture::conditional(&registry::CMAEG_NYXID_CLIENT_ID);
        capture::conditional(&registry::CMAEG_NYXID_CLIENT_SECRET);
        let records = std::sync::Arc::new(
            records::RecordClient::new(
                &config.management.cma_base_url,
                config.management.cma_service_token.as_str(),
            )?
            .with_retained_origins(&retained_origins)?
            .with_service_auth(service_auth)
            .with_channel_mutation_custody(custody),
        );
        let creator_auth = std::sync::Arc::new(auth::CreatorAuthenticator::new(
            &config.management.nyxid_base_url,
        )?);
        (records, creator_auth, None, None)
    };
    capture::resolved(&registry::OWNER_KEY_AUTH, owner_key_auth, Origin::Derived);
    Ok(Composition {
        records,
        creator_auth,
        browser,
        mongo_options,
    })
}

async fn channel_create_authority(
    records: records::RecordClient,
    database: &mongodb::Database,
    issuer: &str,
    required: bool,
    cancellation: bool,
) -> Result<records::RecordClient, records::RecordError> {
    use records::RecordError;
    let reason = match records::mongo::verify_create_fence_floor(database, issuer).await {
        Ok(true) => return Ok(records.with_channel_create_fences(issuer, cancellation)),
        Ok(false) if !required => return Ok(records),
        Ok(false) => "required writer floor missing",
        Err(RecordError::Malformed(_)) => "incompatible writer floor",
        Err(error) => return Err(error),
    };
    tracing::error!(
        record = "writer_floor",
        reason,
        "Channel create authority quarantined"
    );
    Ok(records.quarantine_channel_creates())
}

pub(crate) async fn owner_key_cutover_valid(
    history: &dyn crate::worker_credentials::WorkerHistory,
    cutover_id: &str,
) -> Result<bool, records::RecordError> {
    use records::RecordError;
    let reason = match history.cutover().await {
        Ok(Some(cutover)) if cutover.admits(cutover_id, u64::MAX) => return Ok(true),
        Ok(Some(_)) => "incompatible attestation",
        Ok(None) => "attestation missing",
        Err(RecordError::Malformed(_)) => "attestation decode failed",
        Err(error) => return Err(error),
    };
    tracing::error!(
        record = "owner-lane",
        reason,
        "Owner-key cutover quarantined"
    );
    Ok(false)
}

/// Operator audits must use the same Gateway database authority as the server.
pub(crate) async fn record_client(
    client: records::RecordClient,
) -> Result<records::RecordClient, records::RecordError> {
    let client = client
        .with_channel_mutation_custody(crate::channels::mutation::enabled_from_env().map_err(
            |_| records::RecordError::Rejected("channel custody flag is invalid".into()),
        )?)
        .with_retained_origins(&crate::config::cma_record_origin_aliases().map_err(|_| {
            records::RecordError::Rejected("retained CMA record origins are invalid".into())
        })?)?;
    if !gateway_database_configured() {
        return Ok(client);
    }
    let uri = capture::protected(&registry::CMAEG_MONGODB_URI)
        .map_err(|_| records::RecordError::Rejected("Gateway database URI is required".into()))?;
    let name = capture::protected(&registry::CMAEG_MONGODB_DATABASE)
        .map_err(|_| records::RecordError::Rejected("Gateway database name is required".into()))?;
    let mongo = mongodb::Client::with_uri_str(uri)
        .await
        .map_err(|_| records::RecordError::Unavailable("Gateway database unavailable".into()))?;
    let authority = crate::serve_storage::mongo_authority().map_err(|_| {
        records::RecordError::Rejected("Gateway database authority is invalid".into())
    })?;
    Ok(client.with_database(
        records::mongo::MongoRecords::open_with_authority(mongo.database(&name), authority).await?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::{doc, Document};
    use records::RecordError;

    #[tokio::test]
    #[ignore = "requires an authenticated disposable Mongo replica set"]
    async fn writer_floor_quarantine_distinguishes_absence_and_preserves_corrupt_records() {
        let uri = std::env::var("CMA_AUTHENTICATED_TEST_MONGODB_URI").unwrap();
        let client = mongodb::Client::with_uri_str(uri).await.unwrap();
        let db = client.database(&format!(
            "floor_quarantine_{}",
            uuid::Uuid::new_v4().simple()
        ));
        records::mongo::migrate(&db).await.unwrap();
        let records = records::RecordClient::new("https://cma.example", "fixture-service").unwrap();
        let issuer = "https://issuer.example";
        let legacy = channel_create_authority(records.clone(), &db, issuer, false, false)
            .await
            .unwrap();
        assert!(legacy.require_channel_create_authority().is_ok());
        let required = channel_create_authority(records.clone(), &db, issuer, true, true)
            .await
            .unwrap();
        assert!(required.require_channel_create_authority().is_err());

        records::mongo::migrate_create_fence_floor(&db, issuer)
            .await
            .unwrap();
        let floors = db.collection::<Document>("eg_channel_create_fences");
        let floor = doc! {"_id": "writer_floor"};
        floors
            .update_one(
                floor.clone(),
                doc! {"$set": {"issuer": "https://other.example"}},
            )
            .await
            .unwrap();
        let retained_floor = floors.find_one(floor.clone()).await.unwrap();
        let wrong_issuer = channel_create_authority(records.clone(), &db, issuer, false, false)
            .await
            .unwrap();
        assert!(wrong_issuer.require_channel_create_authority().is_err());
        assert_eq!(floors.find_one(floor).await.unwrap(), retained_floor);
        let markers = db.collection::<Document>(records::mongo::MIGRATIONS);
        let marker = doc! {"_id":"channel_create_fences"};
        markers
            .update_one(marker.clone(), doc! {"$set":{"version":"invalid"}})
            .bypass_document_validation(true)
            .await
            .unwrap();
        let preserved = markers.find_one(marker.clone()).await.unwrap();
        for required in [false, true] {
            let degraded =
                channel_create_authority(records.clone(), &db, issuer, required, required)
                    .await
                    .unwrap();
            assert!(matches!(
                degraded.require_channel_create_authority(),
                Err(RecordError::Unavailable(_))
            ));
            assert!(!degraded.channel_cancellation_enabled());
            assert_eq!(markers.find_one(marker.clone()).await.unwrap(), preserved);
        }
        db.drop().await.unwrap();
    }

    #[test]
    fn mongo_authority_uses_the_retained_typed_setting() {
        use cma_effective_config::{Labels, Protected, Setting};
        use std::{ffi::OsStr, process::Command};

        const PROBE: &str = "CMAEG_TEST_AUTHORITY_EXPECTED";
        if let Ok(expected) = std::env::var(PROBE) {
            let actual = mongo_authority();
            match expected.as_str() {
                "isolated" => assert_eq!(actual, Ok(MongoAuthorityMode::Isolated)),
                "shared-schema" => assert_eq!(actual, Ok(MongoAuthorityMode::SharedSchema)),
                "invalid-label" => assert_eq!(
                    actual,
                    Err("MongoDB authority mode must be isolated or shared-schema")
                ),
                "invalid-encoding" => {
                    assert_eq!(actual, Err("MongoDB authority mode must be valid UTF-8"));
                }
                other => panic!("unknown fixture expectation {other}"),
            }
            return;
        }

        let authority: &'static Setting<Labels> = &registry::CMAEG_MONGODB_AUTHORITY_MODE;
        assert_eq!(
            authority.descriptor().name(),
            "CMAEG_MONGODB_AUTHORITY_MODE"
        );
        for (setting, literal) in [
            (&registry::CMAEG_NYXID_BASE_URL, "CMAEG_NYXID_BASE_URL"),
            (&registry::CMAEG_NYXID_CLIENT_ID, "CMAEG_NYXID_CLIENT_ID"),
            (
                &registry::CMAEG_NYXID_CLIENT_SECRET,
                "CMAEG_NYXID_CLIENT_SECRET",
            ),
        ] {
            let setting: &'static Setting<Protected> = setting;
            assert_eq!(setting.descriptor().name(), literal);
        }

        let check = |value: Option<&OsStr>, expected| {
            let mut command = Command::new(std::env::current_exe().unwrap());
            command
                .args([
                    "--exact",
                    "serve_storage::tests::mongo_authority_uses_the_retained_typed_setting",
                    "--test-threads",
                    "1",
                ])
                .env_clear()
                .env("RUST_MIN_STACK", "33554432")
                .env(PROBE, expected);
            if let Some(value) = value {
                command.env("CMAEG_MONGODB_AUTHORITY_MODE", value);
            }
            let result = command.output().unwrap();
            let stdout = String::from_utf8_lossy(&result.stdout);
            assert!(
                result.status.success() && stdout.contains("1 passed"),
                "{expected}: {stdout}{}",
                String::from_utf8_lossy(&result.stderr)
            );
        };
        check(None, "isolated");
        for (value, expected) in [
            ("isolated", "isolated"),
            ("shared-schema", "shared-schema"),
            ("shared-schema ", "invalid-label"),
        ] {
            check(Some(OsStr::new(value)), expected);
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            check(Some(OsStr::from_bytes(&[0xff])), "invalid-encoding");
        }
    }

    #[tokio::test]
    async fn owner_key_quarantine_keeps_service_keys_out_of_oauth() {
        use crate::worker_credentials::tests::Memory;
        use axum::http::{header, HeaderMap, HeaderValue};

        assert!(!owner_key_cutover_valid(&Memory::default(), "missing")
            .await
            .unwrap());
        let authenticator = auth::CreatorAuthenticator::new("https://issuer.example")
            .unwrap()
            .with_service(
                cma_service_auth::NyxIdAuth::new(
                    "https://issuer.example",
                    cma_service_auth::Service::EventGateway,
                    "fixture-client",
                    "fixture-secret".into(),
                )
                .unwrap(),
            );
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer nyx_fixture"),
        );
        assert!(matches!(
            authenticator.authenticate(&headers).await,
            Err(auth::CreatorAuthError::NotAuthenticated)
        ));
    }
}
