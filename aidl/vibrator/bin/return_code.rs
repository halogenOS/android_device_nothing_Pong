// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The values the calls of `libaacvibrator` return.

use vibrator_pong::PlayTime;

/// Reads the value returned by the calls that play: the play time in milliseconds, or a negative
/// error code.
///
/// # Errors
///
/// The error code, if `value` is negative.
pub fn read_play_time(value: i32) -> Result<PlayTime, i32> {
    u32::try_from(value).map(PlayTime::from_millis).map_err(|_negative| value)
}

/// Reads the value returned by the calls that do not play: zero on success, or an error code.
///
/// # Errors
///
/// The error code, if `value` is not zero.
pub fn read_status(value: i32) -> Result<(), i32> {
    if value == 0 {
        Ok(())
    } else {
        Err(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_non_negative_values_as_play_time() {
        assert_eq!(read_play_time(18), Ok(PlayTime::from_millis(18)));
        assert_eq!(read_play_time(0), Ok(PlayTime::from_millis(0)));
    }

    #[test]
    fn reads_negative_values_as_error_code() {
        assert_eq!(read_play_time(-22), Err(-22));
    }

    #[test]
    fn reads_only_zero_status_as_success() {
        assert_eq!(read_status(0), Ok(()));
        assert_eq!(read_status(-1), Err(-1));
        assert_eq!(read_status(1), Err(1));
    }
}
