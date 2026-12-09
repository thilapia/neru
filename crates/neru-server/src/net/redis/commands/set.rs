use super::{Reply, error, expiration::relative_deadline_fits};
use bytes::Bytes;
use neru_resp2::{SetCondition, SetExpiry};
use neru_store::{
    SetCondition as StoreCondition, SetExpiry as StoreExpiry, SetOptions, Store, StoreError,
};
use std::ops::Range;

/// Translates RESP2 SET metadata into store options.
pub(super) fn options(
    expiry: SetExpiry,
    condition: SetCondition,
    return_previous: bool,
) -> SetOptions {
    let expiry = match expiry {
        SetExpiry::Persistent => StoreExpiry::Persistent,
        SetExpiry::Keep => StoreExpiry::Keep,
        SetExpiry::Relative(ttl) => StoreExpiry::Relative(ttl),
        SetExpiry::UnixTime(deadline) => StoreExpiry::UnixTime(deadline),
    };
    let condition = match condition {
        SetCondition::Always => StoreCondition::Always,
        SetCondition::IfMissing => StoreCondition::IfMissing,
        SetCondition::IfPresent => StoreCondition::IfPresent,
    };

    SetOptions {
        expiry,
        condition,
        return_previous,
    }
}

/// Moves the whole SET frame to the shard and formats the atomic outcome.
pub(super) async fn execute(
    store: &Store,
    frame: Bytes,
    key: Range<usize>,
    value: Range<usize>,
    options: SetOptions,
    command: &'static str,
) -> Reply {
    if let StoreExpiry::Relative(ttl) = options.expiry
        && !relative_deadline_fits(ttl)
    {
        return error::store(StoreError::InvalidTtl, command);
    }

    match store.set_from_frame(frame, key, value, options).await {
        Ok(outcome) if options.return_previous => Reply::value(outcome.previous),
        Ok(outcome) if outcome.applied => Reply::OK,
        Ok(_) => Reply::NIL,
        Err(error) => error::store(error, command),
    }
}
