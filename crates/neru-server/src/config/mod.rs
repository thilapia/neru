mod connection_config;

pub(crate) use connection_config::ConnectionConfig;

use color_eyre::eyre::{WrapErr, bail, eyre};
use neru_store::{EvictionPolicy, StoreConfig};
use serde::{Deserialize, Deserializer, de::Error as _};
use std::ffi::OsString;
use std::num::{NonZeroU64, NonZeroUsize};
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;
use std::{env, fs, io};

/// Startup configuration for the listener, connections, and storage engine.
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ServerConfig {
    /// TCP bind address or hostname with port.
    pub(crate) listen_addr: String,

    /// Shard topology and storage limits.
    #[serde(deserialize_with = "deserialize_store")]
    pub(crate) store: StoreConfig,

    /// Per-connection ingress and reply limits.
    pub(crate) connection: ConnectionConfig,

    /// Time allowed for active connections to finish on shutdown.
    #[serde(
        rename = "shutdown_grace_ms",
        deserialize_with = "deserialize_duration_ms"
    )]
    pub(crate) shutdown_grace: Duration,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            listen_addr: "0.0.0.0:6379".into(),
            store: server_store_defaults(),
            connection: ConnectionConfig::default(),
            shutdown_grace: Duration::from_secs(5),
        }
    }
}

impl ServerConfig {
    /// Loads a TOML file, applies environment overrides, and validates the effective settings.
    pub(crate) fn load() -> color_eyre::Result<Self> {
        let configured_path = env::var_os("NERU_CONFIG");
        let path = configured_path
            .as_deref()
            .map_or(Path::new("neru.toml"), Path::new);
        let mut config: Self = match fs::read_to_string(path) {
            Ok(source) => toml::from_str(&source)
                .wrap_err_with(|| format!("invalid configuration in {}", path.display()))?,
            Err(error) if configured_path.is_none() && error.kind() == io::ErrorKind::NotFound => {
                Self::default()
            }
            Err(error) => {
                return Err(error).wrap_err_with(|| {
                    format!("could not read configuration file {}", path.display())
                });
            }
        };

        config.apply_environment(&|name| env::var_os(name))?;
        config
            .store
            .byte_limit_per_shard
            .get()
            .checked_mul(config.store.shard_count.get() as u64)
            .ok_or_else(|| eyre!("configured total shard byte limit exceeds u64"))?;

        Ok(config)
    }

    /// Applies the environment values that are present to the current configuration.
    fn apply_environment(
        &mut self,
        lookup: &impl Fn(&str) -> Option<OsString>,
    ) -> color_eyre::Result<()> {
        let store = &mut self.store;
        let connection = &mut self.connection;

        if let Some(listen_addr) = setting(lookup, "NERU_LISTEN_ADDR")? {
            self.listen_addr = listen_addr;
        }

        store.shard_count = setting(lookup, "NERU_SHARD_COUNT")?.unwrap_or(store.shard_count);
        store.byte_limit_per_shard =
            setting(lookup, "NERU_BYTE_LIMIT_PER_SHARD")?.unwrap_or(store.byte_limit_per_shard);
        store.initial_entries_per_shard = setting(lookup, "NERU_INITIAL_ENTRIES_PER_SHARD")?
            .unwrap_or(store.initial_entries_per_shard);
        store.queue_depth = setting(lookup, "NERU_SHARD_QUEUE_DEPTH")?.unwrap_or(store.queue_depth);
        store.queued_request_bytes_per_shard =
            setting(lookup, "NERU_QUEUED_REQUEST_BYTES_PER_SHARD")?
                .or(store.queued_request_bytes_per_shard);
        store.expiration_batch_limit =
            setting(lookup, "NERU_EXPIRATION_BATCH_LIMIT")?.unwrap_or(store.expiration_batch_limit);
        store.maintenance_interval_ms = setting(lookup, "NERU_MAINTENANCE_INTERVAL_MS")?
            .unwrap_or(store.maintenance_interval_ms);
        store.eviction_scan_limit =
            setting(lookup, "NERU_EVICTION_SCAN_LIMIT")?.unwrap_or(store.eviction_scan_limit);

        if let Some(policy) = setting::<String>(lookup, "NERU_EVICTION_POLICY")? {
            store.eviction_policy = match policy.as_str() {
                "noeviction" => EvictionPolicy::NoEviction,
                "clock" => EvictionPolicy::Clock,
                _ => bail!("NERU_EVICTION_POLICY must be noeviction or clock"),
            };
        }

        connection.max_frame_bytes =
            setting(lookup, "NERU_MAX_FRAME_BYTES")?.unwrap_or(connection.max_frame_bytes);
        connection.replies_per_batch =
            setting(lookup, "NERU_REPLIES_PER_BATCH")?.unwrap_or(connection.replies_per_batch);
        connection.pending_reply_bytes =
            setting(lookup, "NERU_PENDING_REPLY_BYTES")?.unwrap_or(connection.pending_reply_bytes);

        if let Some(grace_ms) = setting(lookup, "NERU_SHUTDOWN_GRACE_MS")? {
            self.shutdown_grace = Duration::from_millis(grace_ms);
        }

        Ok(())
    }
}

/// Returns standalone server shard defaults on top of shared store defaults.
fn server_store_defaults() -> StoreConfig {
    StoreConfig {
        shard_count: NonZeroUsize::new(16).unwrap(),
        byte_limit_per_shard: NonZeroU64::new(4 * 1024 * 1024).unwrap(),
        ..StoreConfig::default()
    }
}

/// Preserves the server's topology and byte limit when either is omitted from `[store]`.
fn deserialize_store<'de, D: Deserializer<'de>>(deserializer: D) -> Result<StoreConfig, D::Error> {
    let mut table = toml::Table::deserialize(deserializer)?;
    let defaults = server_store_defaults();
    table
        .entry("shard_count")
        .or_insert(toml::Value::Integer(defaults.shard_count.get() as i64));
    table
        .entry("byte_limit_per_shard")
        .or_insert(toml::Value::Integer(
            defaults.byte_limit_per_shard.get() as i64
        ));
    table.try_into().map_err(D::Error::custom)
}

/// Interprets a TOML shutdown grace value as milliseconds.
fn deserialize_duration_ms<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Duration, D::Error> {
    u64::deserialize(deserializer).map(Duration::from_millis)
}

/// Parses an environment override, naming the setting if reading or parsing fails.
fn setting<T: FromStr>(
    lookup: &impl Fn(&str) -> Option<OsString>,
    name: &str,
) -> color_eyre::Result<Option<T>>
where
    T::Err: std::error::Error + Send + Sync + 'static,
{
    let Some(value) = lookup(name) else {
        return Ok(None);
    };
    let value = value
        .into_string()
        .map_err(env::VarError::NotUnicode)
        .wrap_err_with(|| format!("could not read {name}"))?;
    value
        .parse()
        .map(Some)
        .wrap_err_with(|| format!("invalid {name}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn partial_toml_uses_server_defaults_and_environment_overrides_file_values() {
        let mut config: ServerConfig = toml::from_str(
            r#"
listen_addr = "127.0.0.1:6380"
shutdown_grace_ms = 250

[store]
byte_limit_per_shard = 1000
queued_request_bytes_per_shard = 500
eviction_policy = "clock"

[connection]
replies_per_batch = 16
"#,
        )
        .unwrap();

        assert_eq!(config.store.shard_count.get(), 16);
        assert_eq!(config.store.byte_limit_per_shard.get(), 1_000);
        assert_eq!(config.store.eviction_policy, EvictionPolicy::Clock);
        assert_eq!(config.connection.pending_reply_bytes.get(), 256 * 1024);

        config
            .apply_environment(&|name| match name {
                "NERU_BYTE_LIMIT_PER_SHARD" => Some(OsString::from("4096")),
                "NERU_REPLIES_PER_BATCH" => Some(OsString::from("32")),
                _ => None,
            })
            .unwrap();

        assert_eq!(config.listen_addr, "127.0.0.1:6380");
        assert_eq!(config.shutdown_grace, Duration::from_millis(250));
        assert_eq!(config.store.byte_limit_per_shard.get(), 4096);
        assert_eq!(
            config.store.queued_request_bytes_per_shard.unwrap().get(),
            500
        );
        assert_eq!(config.connection.replies_per_batch.get(), 32);
    }

    #[test]
    fn partial_store_table_keeps_the_server_byte_limit() {
        let config: ServerConfig = toml::from_str("[store]\nshard_count = 2").unwrap();
        assert_eq!(config.store.shard_count.get(), 2);
        assert_eq!(config.store.byte_limit_per_shard.get(), 4 * 1024 * 1024);
        assert_eq!(config.store.queue_depth.get(), 64);
    }
}
