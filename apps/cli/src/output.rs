use std::io::IsTerminal;

use serde::Serialize;

use crate::error::CliError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Human,
    Json,
}

#[derive(Debug, Clone, Copy)]
pub struct Output {
    pub format: Format,
    color: bool,
}

impl Output {
    pub fn new(json: bool) -> Self {
        let color = !json
            && std::io::stdout().is_terminal()
            && std::env::var_os("NO_COLOR").is_none()
            && std::env::var("TERM")
                .map(|term| term != "dumb")
                .unwrap_or(true);
        Output {
            format: if json { Format::Json } else { Format::Human },
            color,
        }
    }

    pub fn is_json(&self) -> bool {
        self.format == Format::Json
    }

    pub fn emit<T: Serialize>(&self, value: &T, human: impl FnOnce(&Style) -> String) {
        match self.format {
            Format::Json => match serde_json::to_string_pretty(value) {
                Ok(text) => println!("{text}"),
                Err(error) => eprintln!("error: could not serialize output: {error}"),
            },
            Format::Human => {
                let text = human(&Style { color: self.color });
                if !text.is_empty() {
                    println!("{}", text.trim_end());
                }
            }
        }
    }

    pub fn progress(&self, message: &str) {
        if self.format == Format::Human {
            eprintln!("{}", Style { color: self.color }.dim(message));
        }
    }

    pub fn error(&self, error: &CliError) {
        match self.format {
            Format::Json => {
                let body = serde_json::json!({ "error": error });
                eprintln!(
                    "{}",
                    serde_json::to_string_pretty(&body).unwrap_or_default()
                );
            }
            Format::Human => {
                let style = Style {
                    color: std::io::stderr().is_terminal()
                        && std::env::var_os("NO_COLOR").is_none(),
                };
                eprintln!("{} {}", style.red("error:"), error.message);
                if let Some(hint) = &error.hint {
                    eprintln!("{} {}", style.dim("hint:"), hint);
                }
            }
        }
    }

    pub fn style(&self) -> Style {
        Style { color: self.color }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Style {
    color: bool,
}

impl Style {
    fn paint(&self, code: &str, text: &str) -> String {
        if self.color {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }

    pub fn bold(&self, text: &str) -> String {
        self.paint("1", text)
    }

    pub fn dim(&self, text: &str) -> String {
        self.paint("2", text)
    }

    pub fn green(&self, text: &str) -> String {
        self.paint("32", text)
    }

    pub fn red(&self, text: &str) -> String {
        self.paint("31", text)
    }

    pub fn yellow(&self, text: &str) -> String {
        self.paint("33", text)
    }

    pub fn status(&self, status: &str) -> String {
        match status {
            "completed" | "verified" | "passed" | "ok" | "succeeded" | "production_ready"
            | "functional" | "ready" => self.green(status),
            "failed"
            | "broken"
            | "blocked"
            | "blocked_by_dependency"
            | "error"
            | "missing"
            | "interrupted" => self.red(status),
            "running" | "verifying" | "retrying" | "waiting" | "in_progress" | "warn"
            | "cooling_down" | "queued" | "paused" => self.yellow(status),
            _ => status.to_string(),
        }
    }
}

pub fn table(headers: &[&str], rows: &[Vec<String>], style: &Style) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let visible = |text: &str| strip_ansi(text).chars().count();
    let mut widths: Vec<usize> = headers.iter().map(|header| header.len()).collect();
    for row in rows {
        for (index, cell) in row.iter().enumerate() {
            if let Some(width) = widths.get_mut(index) {
                *width = (*width).max(visible(cell).min(60));
            }
        }
    }
    let mut lines = Vec::with_capacity(rows.len() + 1);
    let header = headers
        .iter()
        .enumerate()
        .map(|(index, header)| format!("{:width$}", header.to_uppercase(), width = widths[index]))
        .collect::<Vec<_>>()
        .join("  ");
    lines.push(style.dim(header.trim_end()));
    for row in rows {
        let line = row
            .iter()
            .enumerate()
            .map(|(index, cell)| {
                let width = widths.get(index).copied().unwrap_or(0);
                let cell = truncate(cell, 60);
                let padding = width.saturating_sub(visible(&cell));
                format!("{cell}{}", " ".repeat(padding))
            })
            .collect::<Vec<_>>()
            .join("  ");
        lines.push(line.trim_end().to_string());
    }
    lines.join("\n")
}

fn truncate(text: &str, max: usize) -> String {
    if strip_ansi(text).chars().count() <= max {
        return text.to_string();
    }
    let plain = strip_ansi(text);
    let cut: String = plain.chars().take(max.saturating_sub(1)).collect();
    format!("{cut}…")
}

fn strip_ansi(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(character) = chars.next() {
        if character == '\x1b' {
            for next in chars.by_ref() {
                if next == 'm' {
                    break;
                }
            }
        } else {
            result.push(character);
        }
    }
    result
}

pub fn relative_time(timestamp: chrono::DateTime<chrono::Utc>) -> String {
    let seconds = (chrono::Utc::now() - timestamp).num_seconds();
    let (value, unit) = match seconds {
        s if s < 0 => return "in the future".to_string(),
        s if s < 60 => return "just now".to_string(),
        s if s < 3600 => (s / 60, "m"),
        s if s < 86_400 => (s / 3600, "h"),
        s => (s / 86_400, "d"),
    };
    format!("{value}{unit} ago")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligns_columns_ignoring_color_codes() {
        let style = Style { color: false };
        let rendered = table(
            &["key", "status"],
            &[
                vec!["A-1".into(), "\x1b[32mok\x1b[0m".into()],
                vec!["A-22".into(), "pending".into()],
            ],
            &style,
        );
        let lines: Vec<&str> = rendered.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[1].starts_with("A-1   "));
    }
}
