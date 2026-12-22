use std::collections::VecDeque;
use std::fmt;
use std::io::Write as _;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value};
use tokio::sync::broadcast;
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};
use tracing_subscriber::registry::Registry;

use crate::config::{LogLevel, RuntimeConfig};
use crate::error::CoreError;
use crate::time::TimestampMillis;

pub const DEFAULT_LOG_BUFFER: usize = 512;
pub const DEFAULT_LOG_CHANNEL_CAPACITY: usize = 256;
pub const REDACTED: &str = "[redacted]";

/// Enregistrement de log structuré, déjà expurgé des secrets.
#[derive(Clone, Debug, PartialEq)]
pub struct LogRecord {
    pub level: LogLevel,
    pub timestamp: TimestampMillis,
    pub service: String,
    pub target: String,
    pub message: String,
    pub fields: Map<String, Value>,
}

impl LogRecord {
    pub fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert("level".into(), Value::String(self.level.as_str().into()));
        object.insert("time".into(), Value::String(self.timestamp.to_rfc3339()));
        object.insert("service".into(), Value::String(self.service.clone()));
        object.insert("target".into(), Value::String(self.target.clone()));
        object.insert("msg".into(), Value::String(self.message.clone()));
        for (key, value) in &self.fields {
            object.insert(key.clone(), value.clone());
        }
        Value::Object(object)
    }

    pub fn to_json_line(&self) -> String {
        self.to_json_value().to_string()
    }

    pub fn to_pretty_line(&self) -> String {
        let mut line = format!(
            "{} {:>5} {} {}: {}",
            self.timestamp.to_rfc3339(),
            self.level.as_str().to_ascii_uppercase(),
            self.service,
            self.target,
            self.message
        );
        for (key, value) in &self.fields {
            let rendered = match value {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            line.push(' ');
            line.push_str(key);
            line.push('=');
            line.push_str(&rendered);
        }
        line
    }
}

/// Bus de logs observable par l'UI mobile : historique borné + diffusion live.
#[derive(Debug)]
pub struct LogHub {
    sender: broadcast::Sender<LogRecord>,
    recent: Mutex<VecDeque<LogRecord>>,
    capacity: usize,
}

impl LogHub {
    pub fn new(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(DEFAULT_LOG_CHANNEL_CAPACITY);
        Self {
            sender,
            recent: Mutex::new(VecDeque::with_capacity(capacity)),
            capacity: capacity.max(1),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<LogRecord> {
        self.sender.subscribe()
    }

    pub fn recent(&self) -> Vec<LogRecord> {
        match self.recent.lock() {
            Ok(guard) => guard.iter().cloned().collect(),
            Err(poisoned) => poisoned.into_inner().iter().cloned().collect(),
        }
    }

    fn publish(&self, record: LogRecord) {
        if let Ok(mut guard) = self.recent.lock() {
            if guard.len() == self.capacity {
                guard.pop_front();
            }
            guard.push_back(record.clone());
        }
        let _ = self.sender.send(record);
    }
}

/// Destination textuelle des logs (stdout en production, mémoire en test).
pub trait LogWriter: Send + Sync {
    fn write_line(&self, line: &str);
}

#[derive(Debug, Default)]
pub struct StdoutWriter;

impl LogWriter for StdoutWriter {
    fn write_line(&self, line: &str) {
        let stdout = std::io::stdout();
        let mut handle = stdout.lock();
        let _ = writeln!(handle, "{line}");
    }
}

#[derive(Debug, Default)]
pub struct StderrWriter;

impl LogWriter for StderrWriter {
    fn write_line(&self, line: &str) {
        eprintln!("{line}");
    }
}

#[derive(Debug, Default)]
pub struct SharedBufferWriter {
    buffer: Mutex<Vec<u8>>,
}

impl SharedBufferWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn contents(&self) -> String {
        match self.buffer.lock() {
            Ok(guard) => String::from_utf8_lossy(&guard).into_owned(),
            Err(poisoned) => String::from_utf8_lossy(&poisoned.into_inner()).into_owned(),
        }
    }
}

impl LogWriter for SharedBufferWriter {
    fn write_line(&self, line: &str) {
        if let Ok(mut guard) = self.buffer.lock() {
            let _ = guard.write_all(line.as_bytes());
            let _ = guard.write_all(b"\n");
        }
    }
}

/// Couche `tracing` qui expurge les secrets, formate et diffuse les événements.
pub struct RedactingLayer {
    hub: Arc<LogHub>,
    service: String,
    pretty: bool,
    writer: Arc<dyn LogWriter>,
}

impl RedactingLayer {
    pub fn new(
        hub: Arc<LogHub>,
        service: impl Into<String>,
        pretty: bool,
        writer: Arc<dyn LogWriter>,
    ) -> Self {
        Self {
            hub,
            service: service.into(),
            pretty,
            writer,
        }
    }
}

impl<S> Layer<S> for RedactingLayer
where
    S: Subscriber,
{
    fn on_event(&self, event: &Event<'_>, _context: Context<'_, S>) {
        let mut visitor = EventVisitor::default();
        event.record(&mut visitor);
        let metadata = event.metadata();
        let record = LogRecord {
            level: level_from_tracing(*metadata.level()),
            timestamp: TimestampMillis::now(),
            service: self.service.clone(),
            target: metadata.target().to_owned(),
            message: redact_text(&visitor.message.unwrap_or_default()),
            fields: redact_fields(visitor.fields),
        };
        let line = if self.pretty {
            record.to_pretty_line()
        } else {
            record.to_json_line()
        };
        self.writer.write_line(&line);
        self.hub.publish(record);
    }
}

/// Handle retourné par [`init`] : fournit l'accès au flux de logs pour l'UI.
#[derive(Clone, Debug)]
pub struct LoggingHandle {
    hub: Arc<LogHub>,
    level: LogLevel,
}

impl LoggingHandle {
    pub fn hub(&self) -> Arc<LogHub> {
        Arc::clone(&self.hub)
    }

    pub fn level(&self) -> LogLevel {
        self.level
    }
}

/// Installe le subscriber global `tracing` (JSON par défaut, pretty en option).
pub fn init(config: &RuntimeConfig) -> Result<LoggingHandle, CoreError> {
    let hub = Arc::new(LogHub::new(DEFAULT_LOG_BUFFER));
    let layer = RedactingLayer::new(
        Arc::clone(&hub),
        config.service_name.clone(),
        config.log_pretty,
        Arc::new(StdoutWriter),
    );
    let subscriber = Registry::default()
        .with(level_filter(config.log_level))
        .with(layer);
    tracing::subscriber::set_global_default(subscriber)
        .map_err(|error| CoreError::Logging(error.to_string()))?;
    Ok(LoggingHandle {
        hub,
        level: config.log_level,
    })
}

/// Installe un subscriber global écrivant sur stderr (utile pour les binaires de debug).
pub fn init_stderr(level: LogLevel, service: &str) -> Result<LoggingHandle, CoreError> {
    let hub = Arc::new(LogHub::new(DEFAULT_LOG_BUFFER));
    let layer = RedactingLayer::new(Arc::clone(&hub), service, false, Arc::new(StderrWriter));
    let subscriber = Registry::default().with(level_filter(level)).with(layer);
    tracing::subscriber::set_global_default(subscriber)
        .map_err(|error| CoreError::Logging(error.to_string()))?;
    Ok(LoggingHandle { hub, level })
}

fn level_filter(level: LogLevel) -> LevelFilter {
    match level {
        LogLevel::Fatal | LogLevel::Error => LevelFilter::ERROR,
        LogLevel::Warn => LevelFilter::WARN,
        LogLevel::Info => LevelFilter::INFO,
        LogLevel::Debug => LevelFilter::DEBUG,
        LogLevel::Trace => LevelFilter::TRACE,
    }
}

fn level_from_tracing(level: tracing::Level) -> LogLevel {
    match level {
        tracing::Level::ERROR => LogLevel::Error,
        tracing::Level::WARN => LogLevel::Warn,
        tracing::Level::INFO => LogLevel::Info,
        tracing::Level::DEBUG => LogLevel::Debug,
        tracing::Level::TRACE => LogLevel::Trace,
    }
}

#[derive(Default)]
struct EventVisitor {
    message: Option<String>,
    fields: Map<String, Value>,
}

impl EventVisitor {
    fn record_value(&mut self, field: &Field, value: Value) {
        if field.name() == "message" {
            self.message = Some(match value {
                Value::String(text) => text,
                other => other.to_string(),
            });
        } else {
            self.fields.insert(field.name().to_owned(), value);
        }
    }
}

impl Visit for EventVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.record_value(field, Value::String(value.to_owned()));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.record_value(field, Value::String(format!("{value:?}")));
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.record_value(field, Value::Bool(value));
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.record_value(field, Value::Number(value.into()));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.record_value(field, Value::Number(value.into()));
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        match serde_json::Number::from_f64(value) {
            Some(number) => self.record_value(field, Value::Number(number)),
            None => self.record_value(field, Value::String(value.to_string())),
        }
    }
}

/// Indique si un champ doit être masqué d'après son nom (dernier segment uniquement).
pub fn is_sensitive_field(name: &str) -> bool {
    let leaf = name.rsplit('.').next().unwrap_or(name);
    matches!(
        leaf.to_ascii_lowercase().as_str(),
        "session"
            | "sessionstring"
            | "session_string"
            | "apihash"
            | "api_hash"
            | "token"
            | "password"
            | "secret"
    )
}

/// Détecte une `SESSION_STRING` teleproto/Telethon en clair.
pub fn looks_like_session_string(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.len() >= 150
        && trimmed.starts_with('1')
        && trimmed.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '/' | '=')
        })
}

/// Masque un texte qui ressemble à un secret connu.
pub fn redact_text(value: &str) -> String {
    if looks_like_session_string(value) {
        REDACTED.to_owned()
    } else {
        value.to_owned()
    }
}

fn redact_fields(fields: Map<String, Value>) -> Map<String, Value> {
    fields
        .into_iter()
        .map(|(key, value)| {
            if is_sensitive_field(&key) {
                (key, Value::String(REDACTED.to_owned()))
            } else {
                (key, redact_value(value))
            }
        })
        .collect()
}

fn redact_value(value: Value) -> Value {
    match value {
        Value::String(text) => Value::String(redact_text(&text)),
        Value::Array(items) => Value::Array(items.into_iter().map(redact_value).collect()),
        Value::Object(map) => Value::Object(redact_fields(map)),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_sensitive_fields_by_leaf_name() {
        assert!(is_sensitive_field("apiHash"));
        assert!(is_sensitive_field("nested.apiHash"));
        assert!(is_sensitive_field("sessionString"));
        assert!(is_sensitive_field("*.session"));
        assert!(is_sensitive_field("session"));
        assert!(!is_sensitive_field("sessionPath"));
        assert!(!is_sensitive_field("username"));
    }

    #[test]
    fn detects_and_redacts_session_strings() {
        let session = format!("1{}", "A".repeat(200));
        assert!(looks_like_session_string(&session));
        assert_eq!(redact_text(&session), REDACTED);
        assert_eq!(redact_text("hello"), "hello");
        assert!(!looks_like_session_string("1short"));
    }

    #[test]
    fn redacts_fields_and_nested_values() {
        let mut nested = Map::new();
        nested.insert("apiHash".into(), Value::String("hash".into()));
        nested.insert("name".into(), Value::String("ok".into()));
        let mut fields = Map::new();
        fields.insert("apiHash".into(), Value::String("hash".into()));
        fields.insert("sessionString".into(), Value::String("session".into()));
        fields.insert("nested".into(), Value::Object(nested));
        fields.insert("count".into(), Value::Number(42.into()));
        let redacted = redact_fields(fields);
        assert_eq!(redacted["apiHash"], Value::String(REDACTED.into()));
        assert_eq!(redacted["sessionString"], Value::String(REDACTED.into()));
        assert_eq!(
            redacted["nested"]["apiHash"],
            Value::String(REDACTED.into())
        );
        assert_eq!(redacted["nested"]["name"], Value::String("ok".into()));
        assert_eq!(redacted["count"], Value::Number(42.into()));
    }

    #[test]
    fn layer_writes_json_and_broadcasts_redacted_records() {
        let hub = Arc::new(LogHub::new(8));
        let writer = Arc::new(SharedBufferWriter::new());
        let layer = RedactingLayer::new(
            Arc::clone(&hub),
            "telegram-user-message",
            false,
            writer.clone(),
        );
        let subscriber = Registry::default().with(layer);
        let mut receiver = hub.subscribe();
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(
                event = "test.event",
                apiHash = "secret-hash",
                count = 3,
                "hello"
            );
        });
        let record = receiver.try_recv().unwrap();
        assert_eq!(record.message, "hello");
        assert_eq!(record.service, "telegram-user-message");
        assert_eq!(record.fields["event"], Value::String("test.event".into()));
        assert_eq!(record.fields["apiHash"], Value::String(REDACTED.into()));
        assert_eq!(record.fields["count"], Value::Number(3.into()));
        let line = writer.contents();
        assert!(line.contains("\"msg\":\"hello\""));
        assert!(line.contains("\"apiHash\":\"[redacted]\""));
        assert!(!line.contains("secret-hash"));
        let recent = hub.recent();
        assert_eq!(recent.len(), 1);
    }

    #[test]
    fn pretty_format_contains_level_and_fields() {
        let record = LogRecord {
            level: LogLevel::Warn,
            timestamp: TimestampMillis(0),
            service: "svc".into(),
            target: "t".into(),
            message: "boom".into(),
            fields: Map::from_iter([("count".into(), Value::Number(2.into()))]),
        };
        assert_eq!(
            record.to_pretty_line(),
            "1970-01-01T00:00:00.000Z  WARN svc t: boom count=2"
        );
    }
}
