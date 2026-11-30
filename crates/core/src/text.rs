use std::sync::LazyLock;

use regex::Regex;
use sha2::{Digest, Sha256};

static SECRET_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"gh[pousr]_[A-Za-z0-9]{20,}",
        r"github_pat_[A-Za-z0-9_]{20,}",
        r"sk-(?:ant-|proj-)?[A-Za-z0-9_\-]{20,}",
        r"xox[abprs]-[A-Za-z0-9\-]{10,}",
        r"AKIA[0-9A-Z]{16}",
        r"AIza[0-9A-Za-z_\-]{35}",
        r"(?i)bearer\s+[A-Za-z0-9._\-]{20,}",
        r"(?i)(?:api[_-]?key|secret|token|password)\s*[=:]\s*['\x22]?[^\s'\x22]{8,}",
        r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----",
    ]
    .iter()
    .filter_map(|pattern| Regex::new(pattern).ok())
    .collect()
});

pub fn redact_secrets(input: &str) -> String {
    let mut output = input.to_string();
    for pattern in SECRET_PATTERNS.iter() {
        output = pattern.replace_all(&output, "[REDACTED]").into_owned();
    }
    output
}

pub fn content_hash(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn normalized_hash(input: &str) -> String {
    let normalized: String = input
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    content_hash(&normalized)
}

pub fn slugify(input: &str) -> String {
    let mut slug = String::with_capacity(input.len());
    let mut last_dash = true;
    for character in input.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "project".to_string()
    } else {
        trimmed
    }
}

pub fn derive_key(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let mut key: String = if words.len() >= 2 {
        words
            .iter()
            .filter_map(|word| word.chars().next())
            .take(4)
            .collect()
    } else {
        let mut letters = String::new();
        let mut previous_upper = false;
        for (index, character) in name.chars().filter(char::is_ascii_alphanumeric).enumerate() {
            let upper = character.is_ascii_uppercase();
            if index == 0 || (upper && !previous_upper) {
                letters.push(character);
            }
            previous_upper = upper;
        }
        if letters.len() < 2 {
            name.chars()
                .filter(char::is_ascii_alphanumeric)
                .take(3)
                .collect()
        } else {
            letters
        }
    };
    key = key.to_ascii_uppercase();
    if key.is_empty() {
        "PRJ".to_string()
    } else {
        key
    }
}

pub fn excerpt(input: &str, max_chars: usize) -> String {
    if input.chars().count() <= max_chars {
        return input.to_string();
    }
    let tail: String = input
        .chars()
        .rev()
        .take(max_chars)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("[... truncated ...]\n{tail}")
}

pub fn estimate_tokens(input: &str) -> usize {
    input.chars().count().div_ceil(4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_common_tokens() {
        let text = "token ghp_abcdefghijklmnopqrstuvwxyz0123 and sk-ant-abcdefghijklmnopqrstuvwx";
        let redacted = redact_secrets(text);
        assert!(!redacted.contains("ghp_"));
        assert!(!redacted.contains("sk-ant"));
        assert_eq!(redact_secrets("plain text"), "plain text");
    }

    #[test]
    fn slugs_and_keys() {
        assert_eq!(slugify("My Cool_Project!"), "my-cool-project");
        assert_eq!(derive_key("agent-runner"), "AR");
        assert_eq!(derive_key("AgentRunner"), "AR");
        assert_eq!(derive_key("zed"), "ZED");
    }

    #[test]
    fn excerpt_keeps_tail() {
        let text = "a".repeat(10) + "END";
        assert!(excerpt(&text, 3).ends_with("END"));
    }

    #[test]
    fn normalized_hash_ignores_whitespace_and_case() {
        assert_eq!(
            normalized_hash("Hello   World"),
            normalized_hash("hello world")
        );
    }
}
