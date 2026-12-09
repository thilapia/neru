use std::time::Duration;

use super::{CommandValidationError, ExpireCondition, SetCondition, SetExpiry, TimeUnit};
use crate::{CommandError, Frame, codec::ArrayChildren, parser::Parser};

/// Parses SET modifiers and normalizes the final expiration argument.
pub(super) fn set_options(
    mut args: ArrayChildren<'_, '_>,
) -> Result<(SetCondition, bool, SetExpiry), CommandValidationError> {
    let mut condition = SetCondition::Always;
    let mut return_previous = false;
    let mut keep_ttl = false;
    let mut expiration: Option<(&[u8], &[u8])> = None;
    while let Some(arg) = args.next() {
        let Frame::BulkString(Some(option)) = arg else {
            return Err(CommandError::Syntax.into());
        };

        if option.eq_ignore_ascii_case(b"NX") && condition != SetCondition::IfPresent {
            condition = SetCondition::IfMissing;
        } else if option.eq_ignore_ascii_case(b"XX") && condition != SetCondition::IfMissing {
            condition = SetCondition::IfPresent;
        } else if option.eq_ignore_ascii_case(b"GET") {
            return_previous = true;
        } else if option.eq_ignore_ascii_case(b"KEEPTTL") && expiration.is_none() {
            keep_ttl = true;
        } else if !keep_ttl
            && [b"EX".as_slice(), b"PX", b"EXAT", b"PXAT"]
                .iter()
                .any(|name| option.eq_ignore_ascii_case(name))
            && expiration.is_none_or(|(previous, _)| option.eq_ignore_ascii_case(previous))
        {
            let Some(Frame::BulkString(Some(amount))) = args.next() else {
                return Err(CommandError::Syntax.into());
            };
            expiration = Some((option, amount));
        } else {
            return Err(CommandError::Syntax.into());
        }
    }

    let expiry = if let Some((option, amount)) = expiration {
        let unit = if option.eq_ignore_ascii_case(b"EX") || option.eq_ignore_ascii_case(b"EXAT") {
            TimeUnit::Seconds
        } else {
            TimeUnit::Milliseconds
        };

        let duration = positive_expiration(amount, unit, "set")?;
        if option.len() == 2 {
            SetExpiry::Relative(duration)
        } else {
            SetExpiry::UnixTime(duration)
        }
    } else if keep_ttl {
        SetExpiry::Keep
    } else {
        SetExpiry::Persistent
    };

    Ok((condition, return_previous, expiry))
}

/// Reads EXPIRE modifiers, including XX combined with a deadline comparison.
pub(super) fn expire_condition(
    args: ArrayChildren<'_, '_>,
    command: &'static str,
) -> Result<ExpireCondition, CommandValidationError> {
    let (mut nx, mut xx, mut gt, mut lt) = (false, false, false, false);
    for arg in args {
        let Frame::BulkString(Some(option)) = arg else {
            return Err(CommandError::Syntax.into());
        };

        if option.eq_ignore_ascii_case(b"NX") {
            nx = true;
        } else if option.eq_ignore_ascii_case(b"XX") {
            xx = true;
        } else if option.eq_ignore_ascii_case(b"GT") {
            gt = true;
        } else if option.eq_ignore_ascii_case(b"LT") {
            lt = true;
        } else {
            return Err(CommandError::Syntax.into());
        }
    }

    if (nx && (xx || gt || lt)) || (gt && lt) {
        return Err(CommandValidationError::IncompatibleOptions(command));
    }

    Ok(match (nx, xx, gt, lt) {
        (_, require_expiry, true, _) => ExpireCondition::Greater { require_expiry },
        (_, require_expiry, _, true) => ExpireCondition::Less { require_expiry },
        (true, ..) => ExpireCondition::NoExpiry,
        (_, true, ..) => ExpireCondition::HasExpiry,
        _ => ExpireCondition::Always,
    })
}

/// Converts a SET or SETEX argument into a strictly positive duration.
pub(super) fn positive_expiration(
    amount: &[u8],
    unit: TimeUnit,
    command: &'static str,
) -> Result<Duration, CommandValidationError> {
    let millis = signed_millis(amount, unit, command)?;
    if millis <= 0 {
        return Err(CommandValidationError::InvalidExpiration(command));
    }

    Ok(Duration::from_millis(millis as u64))
}

/// Parses a signed EXPIRE lifetime and maps nonpositive values to an immediate expiry.
pub(super) fn expire_duration(
    amount: &[u8],
    unit: TimeUnit,
    command: &'static str,
) -> Result<Duration, CommandValidationError> {
    Ok(Duration::from_millis(
        signed_millis(amount, unit, command)?.max(0) as u64,
    ))
}

/// Validates Redis's decimal spelling and signed millisecond conversion.
fn signed_millis(
    amount: &[u8],
    unit: TimeUnit,
    command: &'static str,
) -> Result<i64, CommandValidationError> {
    if !matches!(amount, [b'0'] | [b'1'..=b'9', ..] | [b'-', b'1'..=b'9', ..]) {
        return Err(CommandValidationError::InvalidInteger);
    }

    let value =
        Parser::parse_integer(amount).map_err(|_| CommandValidationError::InvalidInteger)?;
    match unit {
        TimeUnit::Seconds => value
            .checked_mul(1000)
            .ok_or(CommandValidationError::InvalidExpiration(command)),
        TimeUnit::Milliseconds => Ok(value),
    }
}
