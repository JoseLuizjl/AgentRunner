use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use agent_runner_config::MemoryConfig;
use agent_runner_core::Memory;
use agent_runner_store::Store;
use serde_json::{Value, json};

use crate::{EngineError, EngineResult};

const MAX_TEXT_CHARS: usize = 4_000;
const BATCH: usize = 32;
const MIN_SIMILARITY: f32 = 0.25;

pub struct Embedder {
    host: String,
    port: u16,
    pub model: String,
}

fn parse_url(url: &str) -> EngineResult<(String, u16)> {
    let rest = url.strip_prefix("http://").ok_or_else(|| {
        EngineError::Invalid(format!(
            "memory.url must be an http:// address on this machine, got {url}"
        ))
    })?;
    let authority = rest.split('/').next().unwrap_or_default();
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !host.ends_with(']') || host.starts_with('[') => (
            host.trim_matches(['[', ']']).to_string(),
            port.parse::<u16>()
                .map_err(|_| EngineError::Invalid(format!("invalid port in {url}")))?,
        ),
        _ => (authority.trim_matches(['[', ']']).to_string(), 80),
    };
    if !matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") {
        return Err(EngineError::Invalid(format!(
            "memory.url must point to this machine (127.0.0.1, localhost or ::1), got {host}; memory text is never sent elsewhere"
        )));
    }
    Ok((host, port))
}

fn decode_chunked(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(line_end) = rest.windows(2).position(|w| w == b"\r\n") {
        let size_text = String::from_utf8_lossy(&rest[..line_end]);
        let size = usize::from_str_radix(size_text.split(';').next().unwrap_or("0").trim(), 16)
            .unwrap_or(0);
        rest = &rest[line_end + 2..];
        if size == 0 || rest.len() < size {
            break;
        }
        out.extend_from_slice(&rest[..size]);
        rest = &rest[(size + 2).min(rest.len())..];
    }
    out
}

impl Embedder {
    pub fn from_config(config: &MemoryConfig) -> EngineResult<Option<Embedder>> {
        match config.embeddings.as_deref() {
            None => Ok(None),
            Some("ollama") => {
                let (host, port) = parse_url(&config.url)?;
                Ok(Some(Embedder {
                    host,
                    port,
                    model: config.model.clone(),
                }))
            }
            Some(other) => Err(EngineError::Invalid(format!(
                "unknown memory.embeddings backend '{other}'; the supported backend is \"ollama\""
            ))),
        }
    }

    fn post(&self, path: &str, body: &Value) -> EngineResult<Value> {
        let payload = body.to_string();
        let address = (self.host.as_str(), self.port)
            .to_socket_addrs()
            .map_err(|error| EngineError::Unavailable(format!("embedding backend: {error}")))?
            .next()
            .ok_or_else(|| {
                EngineError::Unavailable("embedding backend address not found".into())
            })?;
        let mut stream =
            TcpStream::connect_timeout(&address, Duration::from_secs(3)).map_err(|error| {
                EngineError::Unavailable(format!(
                    "the embedding backend at {}:{} is not reachable ({error}); is Ollama running?",
                    self.host, self.port
                ))
            })?;
        stream.set_read_timeout(Some(Duration::from_secs(120)))?;
        stream.set_write_timeout(Some(Duration::from_secs(30)))?;
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            self.host,
            self.port,
            payload.len()
        );
        stream.write_all(request.as_bytes())?;
        let mut response = Vec::new();
        stream.read_to_end(&mut response)?;
        let split = response
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .ok_or_else(|| {
                EngineError::Unavailable("malformed response from the embedding backend".into())
            })?;
        let head = String::from_utf8_lossy(&response[..split]).to_ascii_lowercase();
        let raw = &response[split + 4..];
        let body = if head.contains("transfer-encoding: chunked") {
            decode_chunked(raw)
        } else {
            raw.to_vec()
        };
        let status_ok = head
            .lines()
            .next()
            .is_some_and(|line| line.contains(" 200"));
        let value: Value = serde_json::from_slice(&body).map_err(|error| {
            EngineError::Unavailable(format!(
                "unexpected response from the embedding backend: {error}"
            ))
        })?;
        if !status_ok {
            let message = value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("request failed");
            return Err(EngineError::Unavailable(format!(
                "the embedding backend refused the request: {message}"
            )));
        }
        Ok(value)
    }

    pub fn embed(&self, texts: &[String]) -> EngineResult<Vec<Vec<f32>>> {
        let value = self.post(
            "/api/embed",
            &json!({ "model": self.model, "input": texts }),
        )?;
        let embeddings = value
            .get("embeddings")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                EngineError::Unavailable("the embedding backend returned no embeddings".into())
            })?;
        let vectors: Vec<Vec<f32>> = embeddings
            .iter()
            .map(|row| {
                row.as_array()
                    .map(|values| {
                        values
                            .iter()
                            .filter_map(Value::as_f64)
                            .map(|v| v as f32)
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect();
        if vectors.len() != texts.len() || vectors.iter().any(Vec::is_empty) {
            return Err(EngineError::Unavailable(
                "the embedding backend returned an unexpected number of embeddings".into(),
            ));
        }
        Ok(vectors)
    }
}

fn memory_text(memory: &Memory) -> String {
    format!("{}\n{}", memory.title, memory.body)
        .chars()
        .take(MAX_TEXT_CHARS)
        .collect()
}

pub fn sync(
    store: &mut Store,
    embedder: &Embedder,
    project_id: i64,
    budget: usize,
) -> EngineResult<usize> {
    let missing = store.memories_missing_embeddings(project_id, &embedder.model, budget)?;
    let mut stored = 0;
    for chunk in missing.chunks(BATCH) {
        let texts: Vec<String> = chunk.iter().map(memory_text).collect();
        let vectors = embedder.embed(&texts)?;
        for (memory, vector) in chunk.iter().zip(vectors) {
            store.put_memory_embedding(
                memory.id,
                &embedder.model,
                &memory.content_hash,
                &vector,
            )?;
            stored += 1;
        }
    }
    Ok(stored)
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let norm =
        a.iter().map(|x| x * x).sum::<f32>().sqrt() * b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm == 0.0 { 0.0 } else { dot / norm }
}

pub fn rank(
    store: &Store,
    embedder: &Embedder,
    project_id: i64,
    query: &str,
    limit: usize,
) -> EngineResult<Vec<(Memory, f32)>> {
    let query_vector = embedder
        .embed(&[query.to_string()])?
        .into_iter()
        .next()
        .unwrap_or_default();
    let mut scored: Vec<(Memory, f32)> = store
        .memory_embeddings(project_id, &embedder.model)?
        .into_iter()
        .map(|(memory, vector)| {
            let score = cosine(&query_vector, &vector);
            (memory, score)
        })
        .filter(|(_, score)| *score >= MIN_SIMILARITY)
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored.truncate(limit);
    Ok(scored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_backends_are_accepted() {
        assert_eq!(
            parse_url("http://127.0.0.1:11434").expect("ok"),
            ("127.0.0.1".into(), 11434)
        );
        assert_eq!(parse_url("http://localhost:8080/").expect("ok").1, 8080);
        assert_eq!(parse_url("http://[::1]:11434").expect("ok").0, "::1");
        assert!(parse_url("http://embeddings.example.com:11434").is_err());
        assert!(parse_url("https://127.0.0.1:11434").is_err());
    }

    #[test]
    fn decodes_chunked_bodies_and_compares_vectors() {
        assert_eq!(
            decode_chunked(b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n"),
            b"hello world"
        );
        assert!((cosine(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!(cosine(&[1.0, 0.0], &[0.0, 1.0]).abs() < 1e-6);
        assert_eq!(cosine(&[1.0], &[1.0, 2.0]), 0.0);
    }

    #[test]
    fn unconfigured_or_unknown_backends() {
        let mut config = MemoryConfig::default();
        assert!(Embedder::from_config(&config).expect("none").is_none());
        config.embeddings = Some("openai".into());
        assert!(Embedder::from_config(&config).is_err());
    }

    fn fake_backend() -> (u16, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = calls.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut buffer = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let read = stream.read(&mut chunk).unwrap_or(0);
                    buffer.extend_from_slice(&chunk[..read]);
                    let text = String::from_utf8_lossy(&buffer);
                    if let Some(split) = text.find("\r\n\r\n") {
                        let length: usize = text[..split]
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if buffer.len() >= split + 4 + length || read == 0 {
                            break;
                        }
                    }
                    if read == 0 {
                        break;
                    }
                }
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let text = String::from_utf8_lossy(&buffer).to_string();
                let body = &text[text.find("\r\n\r\n").map(|i| i + 4).unwrap_or(0)..];
                let request: Value = serde_json::from_str(body).unwrap_or(Value::Null);
                let vectors: Vec<Vec<f32>> = request["input"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .map(|input| {
                        let text = input.as_str().unwrap_or_default().to_lowercase();
                        let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
                        vec![
                            if has(&["login", "sign", "authentication"]) {
                                1.0
                            } else {
                                0.0
                            },
                            if has(&["sqlite", "storage", "database"]) {
                                1.0
                            } else {
                                0.0
                            },
                            0.01,
                        ]
                    })
                    .collect();
                let payload = json!({ "embeddings": vectors }).to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
                    payload.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        (port, calls)
    }

    #[test]
    fn hybrid_search_ranks_by_meaning_and_falls_back_to_full_text() {
        use agent_runner_core::{MemoryKind, Provenance};
        use agent_runner_store::{NewMemory, NewProject};

        let mut store = Store::open_in_memory().expect("store");
        let project = store
            .insert_project(&NewProject {
                name: "Sem".into(),
                root_path: "/sem".into(),
                ..NewProject::default()
            })
            .expect("project");
        let add = |store: &mut Store, title: &str, body: &str| {
            store
                .add_memory(&NewMemory {
                    project_id: project.id,
                    kind: MemoryKind::Architectural,
                    title: title.into(),
                    body: body.into(),
                    tags: vec![],
                    provenance: Provenance::default(),
                    task_id: None,
                })
                .expect("memory")
                .0
        };
        let login = add(
            &mut store,
            "Login redirect bug",
            "Users were sent to the landing page after signing in.",
        );
        let database = add(
            &mut store,
            "Database choice",
            "We keep data in SQLite with WAL.",
        );
        let (port, calls) = fake_backend();
        let embedder = Embedder {
            host: "127.0.0.1".into(),
            port,
            model: "fake".into(),
        };
        let result = crate::knowledge::search_with(
            &mut store,
            &project,
            "which storage engine",
            5,
            Some(&embedder),
        )
        .expect("search");
        assert!(result.semantic, "{:?}", result.note);
        assert_eq!(result.hits[0].reference, format!("memory:{}", database.id));
        assert!(result.hits[0].similarity.is_some_and(|s| s > 0.9));
        assert!(
            !result
                .hits
                .iter()
                .any(|h| h.reference == format!("memory:{}", login.id) && h.similarity.is_some())
        );
        assert_eq!(
            store
                .memories_missing_embeddings(project.id, "fake", 10)
                .expect("missing")
                .len(),
            0
        );
        let before = calls.load(std::sync::atomic::Ordering::SeqCst);
        crate::knowledge::search_with(
            &mut store,
            &project,
            "authentication problem",
            5,
            Some(&embedder),
        )
        .expect("search");
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst) - before,
            1,
            "embeddings are cached; only the query is embedded"
        );

        let offline = Embedder {
            host: "127.0.0.1".into(),
            port: 9,
            model: "fake".into(),
        };
        let fallback =
            crate::knowledge::search_with(&mut store, &project, "SQLite", 5, Some(&offline))
                .expect("search");
        assert!(!fallback.semantic);
        assert!(fallback.note.is_some_and(|n| n.contains("full-text")));
        assert_eq!(
            fallback.hits[0].reference,
            format!("memory:{}", database.id)
        );
    }
}
