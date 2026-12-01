use std::sync::LazyLock;

use chrono::{DateTime, TimeZone, Utc};
use regex::Regex;

use crate::types::{Failure, FailureKind};

static ISO_TIME: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}(?::\d{2})?(?:\.\d+)?(?:Z|[+-]\d{2}:?\d{2})").ok()
});
static EPOCH_TIME: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:reset|retry|resets_at|resetsAt|until)\D{0,12}(\d{10})\b").ok()
});
static RETRY_AFTER: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:retry[- ]after|try again in)\D{0,4}(\d+)\s*(s|sec|seconds?|m|min|minutes?|h|hours?)\b").ok()
});

pub fn parse_reset_time(text: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    if let Some(regex) = ISO_TIME.as_ref()
        && let Some(found) = regex.find(text)
        && let Ok(parsed) = DateTime::parse_from_rfc3339(&found.as_str().replace(' ', "T"))
    {
        let parsed = parsed.with_timezone(&Utc);
        if parsed > now {
            return Some(parsed);
        }
    }
    if let Some(regex) = EPOCH_TIME.as_ref()
        && let Some(captures) = regex.captures(text)
        && let Some(seconds) = captures.get(1).and_then(|m| m.as_str().parse::<i64>().ok())
        && let Some(parsed) = Utc.timestamp_opt(seconds, 0).single()
        && parsed > now
    {
        return Some(parsed);
    }
    if let Some(regex) = RETRY_AFTER.as_ref()
        && let Some(captures) = regex.captures(text)
        && let Some(amount) = captures.get(1).and_then(|m| m.as_str().parse::<i64>().ok())
    {
        let unit = captures
            .get(2)
            .map(|m| m.as_str().to_ascii_lowercase())
            .unwrap_or_default();
        let seconds = match unit.chars().next() {
            Some('h') => amount * 3600,
            Some('m') => amount * 60,
            _ => amount,
        };
        return Some(now + chrono::Duration::seconds(seconds));
    }
    None
}

pub fn classify_text(text: &str, now: DateTime<Utc>) -> Option<Failure> {
    let lower = text.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| lower.contains(needle));
    let kind = if has(&[
        "prompt is too long",
        "context window",
        "context length",
        "maximum context",
        "context_length_exceeded",
        "input is too long",
        "conversation is too long",
        "error_max_turns",
        "maximum number of turns",
    ]) {
        FailureKind::ContextExhausted
    } else if has(&[
        "usage limit",
        "quota",
        "limit reached",
        "hit your limit",
        "out of credits",
        "credit balance",
        "weekly limit",
        "plan limit",
    ]) {
        FailureKind::UsageLimit
    } else if has(&[
        "rate limit",
        "rate_limit",
        "too many requests",
        " 429",
        "status 429",
        "\"429\"",
    ]) {
        FailureKind::RateLimit
    } else if has(&[
        "not logged in",
        "please log in",
        "please login",
        "authentication",
        "unauthorized",
        "invalid api key",
        "401",
        "token expired",
        "expired token",
        "login required",
        "run `claude auth",
        "codex login",
    ]) {
        FailureKind::Authentication
    } else if has(&[
        "could not resolve host",
        "enotfound",
        "econnreset",
        "econnrefused",
        "network error",
        "connection refused",
        "connection reset",
        "dns",
        "socket hang up",
        "offline",
    ]) {
        FailureKind::Network
    } else if has(&[
        "overloaded",
        " 529",
        " 503",
        "service unavailable",
        "internal server error",
        " 500 ",
        "bad gateway",
        " 502",
    ]) {
        FailureKind::ProviderOutage
    } else if has(&[
        "permission denied",
        "access is denied",
        "operation not permitted",
        "eacces",
        "eperm",
    ]) {
        FailureKind::Permission
    } else if has(&[
        "unknown option",
        "unexpected argument",
        "unrecognized option",
        "not supported",
    ]) {
        FailureKind::Unsupported
    } else {
        return None;
    };
    let message = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .find(|line| {
            let lower = line.to_ascii_lowercase();
            [
                "limit",
                "429",
                "auth",
                "login",
                "network",
                "resolve",
                "overloaded",
                "denied",
                "unsupported",
                "unknown option",
                "unexpected argument",
                "quota",
                "credit",
                "context",
                "too long",
                "turns",
            ]
            .iter()
            .any(|needle| lower.contains(needle))
        })
        .unwrap_or_else(|| text.trim())
        .chars()
        .take(400)
        .collect();
    let retry_at = if kind.is_transient() {
        parse_reset_time(text, now)
    } else {
        None
    };
    Some(Failure {
        kind,
        message,
        retry_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_common_provider_errors() {
        let now = Utc::now();
        let cases = [
            (
                "Claude usage limit reached. Your limit will reset at 5pm",
                FailureKind::UsageLimit,
            ),
            ("Error: 429 Too Many Requests", FailureKind::RateLimit),
            (
                "Invalid API key · Please run /login",
                FailureKind::Authentication,
            ),
            (
                "fatal: Could not resolve host: api.openai.com",
                FailureKind::Network,
            ),
            ("API Error: 529 Overloaded", FailureKind::ProviderOutage),
            (
                "error: unexpected argument '--json' found",
                FailureKind::Unsupported,
            ),
            (
                "API Error: 400 prompt is too long: 210000 tokens > 200000 maximum",
                FailureKind::ContextExhausted,
            ),
            (
                "Codex ran out of room in the model's context window",
                FailureKind::ContextExhausted,
            ),
            (
                "Claude Code reported error_max_turns",
                FailureKind::ContextExhausted,
            ),
        ];
        for (text, expected) in cases {
            assert_eq!(
                classify_text(text, now).map(|f| f.kind),
                Some(expected),
                "{text}"
            );
        }
        assert!(classify_text("tests failed: 3 assertions", now).is_none());
    }

    #[test]
    fn extracts_reset_times() {
        let now = Utc
            .with_ymd_and_hms(2026, 11, 30, 10, 0, 0)
            .single()
            .expect("time");
        let iso = parse_reset_time("limit resets at 2026-11-30T15:00:00Z", now).expect("iso");
        assert_eq!(
            iso,
            Utc.with_ymd_and_hms(2026, 11, 30, 15, 0, 0)
                .single()
                .expect("time")
        );
        let relative =
            parse_reset_time("Rate limited. Retry-After: 120 seconds", now).expect("relative");
        assert_eq!(relative, now + chrono::Duration::seconds(120));
        let epoch = parse_reset_time("resetsAt 1796067000", now).expect("epoch");
        assert_eq!(epoch.timestamp(), 1_796_067_000);
        assert!(parse_reset_time("resets at 2020-01-01T00:00:00Z", now).is_none());
    }
}
