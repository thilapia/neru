use thiserror::Error;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("the maximum memory allocation has been reached and eviction is not possible")]
    MemoryLimitReached,
}
