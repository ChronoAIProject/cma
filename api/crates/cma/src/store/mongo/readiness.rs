//! Keep both readiness commands independent of application pool contention.
use layer2_core::StoreError;
use mongodb::{bson::doc, options::ClientOptions, Client, Database};

pub(crate) struct MongoReadiness(Database);

impl MongoReadiness {
    pub(crate) async fn connect(uri: &str, database: &str) -> Result<Self, StoreError> {
        if let Some(database) = crate::startup::Dependency::readiness_database() {
            return Ok(Self(database));
        }
        let options = options(uri, database).await?;
        let client = Client::with_options(options).map_err(|_| unavailable())?;
        Ok(Self(client.database(database)))
    }

    pub(crate) async fn startup_database(
        uri: &str,
        database: &str,
        selection: std::time::Duration,
    ) -> Result<Database, StoreError> {
        let mut options = options(uri, database).await?;
        options.server_selection_timeout = Some(selection);
        options.connect_timeout = Some(selection);
        options.selection_criteria = Some(mongodb::options::ReadPreference::Primary.into());
        let client = Client::with_options(options).map_err(|_| unavailable())?;
        Ok(client.database(database))
    }
}

async fn options(uri: &str, database: &str) -> Result<ClientOptions, StoreError> {
    let mut options = ClientOptions::parse(uri).await.map_err(|_| unavailable())?;
    options.default_database = Some(database.to_owned());
    options.max_pool_size = Some(1);
    options.min_pool_size = Some(0);
    super::super::mongo_latency::observe_pool(&mut options, "readiness", "readiness");
    crate::startup::Dependency::attach(&mut options);
    Ok(options)
}

fn unavailable() -> StoreError {
    StoreError::Unavailable("configure MongoDB readiness client".into())
}

pub(super) async fn check(database: &Database) -> Result<(), StoreError> {
    database
        .run_command(doc! { "ping": 1 })
        .await
        .map_err(|error| {
            crate::startup::observe_mongo_startup_error(&error);
            StoreError::Unavailable("ping MongoDB".into())
        })?;
    super::super::billing_authority::require_legacy_compatible(database).await
}

#[async_trait::async_trait]
impl crate::health::ReadinessProbe for MongoReadiness {
    async fn ping(&self) -> Result<(), StoreError> {
        check(&self.0).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn uri_options_survive_the_readiness_pool_override() {
        let fixture_password = uuid::Uuid::new_v4().simple();
        let uri = format!(
            "mongodb://fixture:{fixture_password}@localhost/auth_db?replicaSet=fixture&tls=true&readPreference=secondaryPreferred&maxPoolSize=30&minPoolSize=5"
        );
        let original = ClientOptions::parse(&uri).await.unwrap();
        let readiness = options(&uri, "app_db").await.unwrap();
        assert_eq!(readiness.hosts, original.hosts);
        assert_eq!(readiness.repl_set_name, original.repl_set_name);
        assert_eq!(readiness.tls, original.tls);
        assert_eq!(readiness.selection_criteria, original.selection_criteria);
        assert!(readiness.credential == original.credential);
        assert_eq!(readiness.default_database.as_deref(), Some("app_db"));
        assert_eq!(readiness.max_pool_size, Some(1));
        assert_eq!(readiness.min_pool_size, Some(0));
    }
}
