mod connection_config;

pub(crate) use connection_config::ConnectionConfig;

use color_eyre::eyre::{WrapErr, bail, eyre};
use neru_store::{EvictionPolicy, StoreConfig};
use std::env;
use std::ffi::OsString;
use std::num::{NonZeroU64, NonZeroUsize};
use std::str::FromStr;
use std::time::Duration;

/// Startup configuration for the listener, connections, and storage engine.

pub(crate) struct ServerConfig {
    /// TCP bind address or hostname with port.
    pub(crate) listen_addr: String,

    /// Shard topology and storage limits.
    pub(crate) store: StoreConfig,

    /// Per-connection ingress and reply limits.
    pub(crate) connection: ConnectionConfig,

    /// Time allowed for active connections to finish on shutdown.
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
    /// Loads environment overrides and validates the effective settings.
    pub(crate) fn from_env() -> color_eyre::Result<Self> {
        let mut config = Self::default();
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
