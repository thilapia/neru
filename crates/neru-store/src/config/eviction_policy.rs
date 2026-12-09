use serde::Deserialize;

/// Policy for admitting writes when expired entries cannot free enough backing.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvictionPolicy {
    /// Reject the write while preserving all live entries.
    #[default]
    #[serde(rename = "noeviction")]
    NoEviction,

    /// Give recently accessed entries a second chance during a bounded scan.
    Clock,
}
