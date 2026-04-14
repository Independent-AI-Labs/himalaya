use std::time::Duration;

/// Rate limit configuration for batch sending.
#[derive(Debug, Clone)]
pub struct RateLimit {
    /// Maximum number of messages per time window.
    pub messages: u32,
    /// Time window duration.
    pub per: Duration,
}

impl RateLimit {
    /// Calculate the delay between individual sends.
    pub fn delay(&self) -> Duration {
        if self.messages == 0 {
            return Duration::from_secs(0);
        }
        self.per / self.messages
    }
}

/// Parse a rate limit string like "10/min", "1/sec", "500/hour".
pub fn parse_rate_limit(s: &str) -> Result<RateLimit, String> {
    let parts: Vec<&str> = s.splitn(2, '/').collect();
    if parts.len() != 2 {
        return Err(format!(
            "invalid rate limit '{s}': expected format N/sec, N/min, or N/hour"
        ));
    }

    let messages: u32 = parts[0]
        .trim()
        .parse()
        .map_err(|_| format!("invalid rate limit count '{}': expected a positive integer", parts[0]))?;

    if messages == 0 {
        return Err("rate limit count must be greater than zero".to_owned());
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
}
