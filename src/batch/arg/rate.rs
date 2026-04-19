use std::time::Duration;

/// Default rate when `--rate` is omitted (SPEC-MAIL §8: one message per second).
pub const DEFAULT_DELAY: Duration = Duration::from_secs(1);

/// Rate limit configuration for batch sending.
///
/// The special value `messages == 0` means *unlimited* — the caller issues no
/// delay between sends. Use [`RateLimit::unlimited`] to construct it.
#[derive(Debug, Clone)]
pub struct RateLimit {
    /// Maximum number of messages per time window. ``0`` = unlimited.
    pub messages: u32,
    /// Time window duration.
    pub per: Duration,
}

impl RateLimit {
    /// Construct the sentinel "no rate limit" value.
    pub const fn unlimited() -> Self {
        Self { messages: 0, per: Duration::from_secs(1) }
    }

    /// Return true if this is the "unlimited" sentinel.
    pub const fn is_unlimited(&self) -> bool {
        self.messages == 0
    }

    /// Calculate the delay between individual sends.
    pub fn delay(&self) -> Duration {
        if self.is_unlimited() {
            return Duration::from_secs(0);
        }
        self.per / self.messages
    }
}

/// Resolve the effective per-send delay for a batch command.
///
/// * `None`            → the user did not pass `--rate`, apply the safe
///   default of [`DEFAULT_DELAY`] (1/sec) per SPEC-MAIL §8.
/// * `Some(unlimited)` → explicit opt-in, no delay.
/// * `Some(rate)`      → use the rate's computed delay.
pub fn effective_delay(rate: Option<&RateLimit>) -> Duration {
    match rate {
        None => DEFAULT_DELAY,
        Some(r) if r.is_unlimited() => Duration::from_secs(0),
        Some(r) => r.delay(),
    }
}

/// Parse a rate limit string like "10/min", "1/sec", "500/hour",
/// or the literal ``"unlimited"`` for explicit opt-out.
pub fn parse_rate_limit(s: &str) -> Result<RateLimit, String> {
    let trimmed = s.trim();
    if trimmed.eq_ignore_ascii_case("unlimited") {
        return Ok(RateLimit::unlimited());
    }

    let parts: Vec<&str> = trimmed.splitn(2, '/').collect();
    if parts.len() != 2 {
        return Err(format!(
            "invalid rate limit '{s}': expected format N/sec, N/min, N/hour, or 'unlimited'"
        ));
    }

    let messages: u32 = parts[0]
        .trim()
        .parse()
        .map_err(|_| format!("invalid rate limit count '{}': expected a positive integer", parts[0]))?;

    if messages == 0 {
        return Err("rate limit count must be greater than zero (use 'unlimited' instead)".to_owned());
    }

    let per = match parts[1].trim() {
        "s" | "sec" | "second" => Duration::from_secs(1),
        "m" | "min" | "minute" => Duration::from_secs(60),
        "h" | "hr" | "hour" => Duration::from_secs(3600),
        other => {
            return Err(format!(
                "unknown time unit '{other}': expected sec, min, or hour"
            ))
        }
    };

    Ok(RateLimit { messages, per })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_per_second() {
        let rl = parse_rate_limit("5/sec").unwrap();
        assert_eq!(rl.messages, 5);
        assert_eq!(rl.per, Duration::from_secs(1));
    }

    #[test]
    fn test_parse_per_minute() {
        let rl = parse_rate_limit("10/min").unwrap();
        assert_eq!(rl.messages, 10);
        assert_eq!(rl.per, Duration::from_secs(60));
    }

    #[test]
    fn test_parse_per_hour() {
        let rl = parse_rate_limit("500/hour").unwrap();
        assert_eq!(rl.messages, 500);
        assert_eq!(rl.per, Duration::from_secs(3600));
    }

    #[test]
    fn test_parse_short_units() {
        let s = parse_rate_limit("1/s").unwrap();
        assert_eq!(s.per, Duration::from_secs(1));
        let m = parse_rate_limit("2/m").unwrap();
        assert_eq!(m.per, Duration::from_secs(60));
        let h = parse_rate_limit("3/h").unwrap();
        assert_eq!(h.per, Duration::from_secs(3600));
    }

    #[test]
    fn test_parse_invalid_no_slash() {
        assert!(parse_rate_limit("10min").is_err());
    }

    #[test]
    fn test_parse_invalid_unit() {
        assert!(parse_rate_limit("10/day").is_err());
    }

    #[test]
    fn test_parse_invalid_count() {
        assert!(parse_rate_limit("abc/sec").is_err());
    }

    #[test]
    fn test_parse_zero_count() {
        assert!(parse_rate_limit("0/sec").is_err());
    }

    #[test]
    fn test_delay_calculation() {
        let rl = RateLimit {
            messages: 10,
            per: Duration::from_secs(60),
        };
        assert_eq!(rl.delay(), Duration::from_secs(6));
    }

    #[test]
    fn test_delay_per_second() {
        let rl = parse_rate_limit("2/sec").unwrap();
        assert_eq!(rl.delay(), Duration::from_millis(500));
    }

    #[test]
    fn test_delay_single_message() {
        let rl = parse_rate_limit("1/min").unwrap();
        assert_eq!(rl.delay(), Duration::from_secs(60));
    }

    // SPEC-MAIL §8: `--rate unlimited` is the only way to ask for no delay,
    // and the bare `0/sec` literal remains rejected so `unlimited` is a
    // conscious opt-in.
    #[test]
    fn test_parse_unlimited_literal() {
        let rl = parse_rate_limit("unlimited").unwrap();
        assert!(rl.is_unlimited());
        assert_eq!(rl.delay(), Duration::from_secs(0));
    }

    #[test]
    fn test_parse_unlimited_case_insensitive() {
        assert!(parse_rate_limit("UNLIMITED").unwrap().is_unlimited());
        assert!(parse_rate_limit("Unlimited").unwrap().is_unlimited());
    }

    #[test]
    fn test_parse_zero_count_still_rejected() {
        let err = parse_rate_limit("0/sec").unwrap_err();
        assert!(err.contains("unlimited"));
    }

    // SPEC-MAIL §8: missing `--rate` applies the default 1/sec.
    #[test]
    fn test_effective_delay_none_is_default() {
        assert_eq!(effective_delay(None), DEFAULT_DELAY);
        assert_eq!(DEFAULT_DELAY, Duration::from_secs(1));
    }

    #[test]
    fn test_effective_delay_unlimited_is_zero() {
        let unlim = RateLimit::unlimited();
        assert_eq!(effective_delay(Some(&unlim)), Duration::from_secs(0));
    }

    #[test]
    fn test_effective_delay_rate() {
        let rl = parse_rate_limit("4/sec").unwrap();
        assert_eq!(effective_delay(Some(&rl)), Duration::from_millis(250));
    }
}
