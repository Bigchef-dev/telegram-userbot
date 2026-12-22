use std::collections::HashMap;
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use crate::schedule::ScheduleClock;
use crate::secret::SecretString;

pub const DEFAULT_SERVICE_NAME: &str = "telegram-user-message";
pub const DEFAULT_EXECUTION_POLL_INTERVAL: Duration = Duration::from_secs(10);
pub const DEFAULT_POLL_SYNC_INTERVAL: Duration = Duration::from_secs(60);
pub const DEFAULT_CAMPAIGN_SEND_DELAY: Duration = Duration::from_secs(2);
pub const DEFAULT_EXPORT_RETENTION: Duration = Duration::from_secs(7 * 24 * 60 * 60);
pub const MIN_EXECUTION_POLL_INTERVAL: Duration = Duration::from_secs(1);
pub const MIN_POLL_SYNC_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Fatal,
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl LogLevel {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "fatal" => Some(Self::Fatal),
            "error" => Some(Self::Error),
            "warn" | "warning" => Some(Self::Warn),
            "info" => Some(Self::Info),
            "debug" => Some(Self::Debug),
            "trace" | "verbose" => Some(Self::Trace),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fatal => "fatal",
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
            Self::Trace => "trace",
        }
    }
}

impl fmt::Display for LogLevel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("variable d'environnement requise manquante : {0}")]
    Missing(String),
    #[error("valeur invalide pour {key} : {message}")]
    Invalid { key: String, message: String },
}

impl ConfigError {
    fn invalid(key: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Invalid {
            key: key.into(),
            message: message.into(),
        }
    }
}

/// Configuration validée du runtime, indépendante de l'hôte.
#[derive(Clone, Debug)]
pub struct RuntimeConfig {
    pub api_id: i32,
    pub api_hash: SecretString,
    pub session_string: Option<SecretString>,
    pub db_path: PathBuf,
    pub export_dir: PathBuf,
    pub execution_poll_interval: Duration,
    pub poll_sync_interval: Duration,
    pub campaign_send_delay: Duration,
    pub log_level: LogLevel,
    pub log_pretty: bool,
    pub autoconnect: bool,
    pub service_name: String,
    pub export_retention: Option<Duration>,
    /// Fuseau IANA utilisé pour interpréter les dates saisies (`.rappel planifier`).
    pub schedule_timezone: ScheduleClock,
}

impl RuntimeConfig {
    /// Construit une configuration à partir d'une carte d'environnement et d'un
    /// répertoire de base pour résoudre les chemins relatifs.
    ///
    /// Ne lit jamais l'environnement du processus : l'hôte (CLI, pont mobile) fournit la
    /// carte et le répertoire courant.
    pub fn from_map(env: &HashMap<String, String>, base_dir: &Path) -> Result<Self, ConfigError> {
        let api_id = required(env, "API_ID")?
            .parse::<i32>()
            .map_err(|error| ConfigError::invalid("API_ID", error.to_string()))?;
        let api_hash = required(env, "API_HASH")?;
        let session_string = optional(env, "SESSION_STRING").map(SecretString::new);

        let db_path = resolve_db_path(env, base_dir)?;
        let export_dir = match optional(env, "EXPORT_DIR") {
            Some(value) => resolve_path(base_dir, &value),
            None => match db_path.parent() {
                Some(parent) => parent.join("exports"),
                None => base_dir.join("exports"),
            },
        };

        let execution_poll_interval = duration_from_env_ms(
            env,
            "EXECUTION_POLL_INTERVAL_MS",
            DEFAULT_EXECUTION_POLL_INTERVAL,
        )?;
        let poll_sync_interval =
            duration_from_env_ms(env, "POLL_SYNC_INTERVAL_MS", DEFAULT_POLL_SYNC_INTERVAL)?;
        let campaign_send_delay =
            duration_from_env_ms(env, "CAMPAIGN_SEND_DELAY_MS", DEFAULT_CAMPAIGN_SEND_DELAY)?;

        let log_level = match optional(env, "LOG_LEVEL") {
            Some(value) => LogLevel::parse(&value).ok_or_else(|| {
                ConfigError::invalid("LOG_LEVEL", format!("niveau inconnu : {value}"))
            })?,
            None => LogLevel::Info,
        };
        let log_pretty = bool_from_env(env, "LOG_PRETTY", false)?;
        let autoconnect = bool_from_env(env, "TELEGRAM_AUTOCONNECT", true)?;
        let service_name =
            optional(env, "SERVICE_NAME").unwrap_or_else(|| DEFAULT_SERVICE_NAME.to_owned());
        let schedule_timezone = match optional(env, "SCHEDULE_TIMEZONE") {
            Some(value) => ScheduleClock::named(&value)
                .map_err(|error| ConfigError::invalid("SCHEDULE_TIMEZONE", error.to_string()))?,
            None => ScheduleClock::default(),
        };
        let export_retention = match optional(env, "EXPORT_RETENTION_DAYS") {
            Some(value) => {
                let days = value.parse::<u64>().map_err(|error| {
                    ConfigError::invalid("EXPORT_RETENTION_DAYS", error.to_string())
                })?;
                if days == 0 {
                    None
                } else {
                    Some(Duration::from_secs(days.saturating_mul(86_400)))
                }
            }
            None => Some(DEFAULT_EXPORT_RETENTION),
        };

        let config = Self {
            api_id,
            api_hash: SecretString::new(api_hash),
            session_string,
            db_path,
            export_dir,
            execution_poll_interval,
            poll_sync_interval,
            campaign_send_delay,
            log_level,
            log_pretty,
            autoconnect,
            service_name,
            export_retention,
            schedule_timezone,
        };
        config.validate()?;
        Ok(config)
    }

    /// Échoue au démarrage si la configuration est incohérente.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.api_id <= 0 {
            return Err(ConfigError::invalid(
                "API_ID",
                "doit être un entier positif",
            ));
        }
        if self.api_hash.is_empty() {
            return Err(ConfigError::Missing("API_HASH".to_owned()));
        }
        if self.autoconnect && self.session_string.is_none() {
            return Err(ConfigError::Missing("SESSION_STRING".to_owned()));
        }
        if self.db_path.as_os_str().is_empty() || !self.db_path.is_absolute() {
            return Err(ConfigError::invalid(
                "DATABASE_URL",
                "le chemin de base doit être absolu",
            ));
        }
        if self.export_dir.as_os_str().is_empty() || !self.export_dir.is_absolute() {
            return Err(ConfigError::invalid(
                "EXPORT_DIR",
                "le répertoire d'export doit être absolu",
            ));
        }
        if self.execution_poll_interval < MIN_EXECUTION_POLL_INTERVAL {
            return Err(ConfigError::invalid(
                "EXECUTION_POLL_INTERVAL_MS",
                format!(
                    "doit être supérieur ou égal à {} ms",
                    MIN_EXECUTION_POLL_INTERVAL.as_millis()
                ),
            ));
        }
        if self.poll_sync_interval < MIN_POLL_SYNC_INTERVAL {
            return Err(ConfigError::invalid(
                "POLL_SYNC_INTERVAL_MS",
                format!(
                    "doit être supérieur ou égal à {} ms",
                    MIN_POLL_SYNC_INTERVAL.as_millis()
                ),
            ));
        }
        if self.service_name.trim().is_empty() {
            return Err(ConfigError::invalid(
                "SERVICE_NAME",
                "ne peut pas être vide",
            ));
        }
        Ok(())
    }
}

fn required(env: &HashMap<String, String>, key: &str) -> Result<String, ConfigError> {
    match optional(env, key) {
        Some(value) => Ok(value),
        None => Err(ConfigError::Missing(key.to_owned())),
    }
}

fn optional(env: &HashMap<String, String>, key: &str) -> Option<String> {
    env.get(key)
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn bool_from_env(
    env: &HashMap<String, String>,
    key: &str,
    default: bool,
) -> Result<bool, ConfigError> {
    match optional(env, key) {
        Some(value) => match value.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "oui" => Ok(true),
            "false" | "0" | "no" | "non" => Ok(false),
            _ => Err(ConfigError::invalid(
                key,
                format!("booléen attendu : {value}"),
            )),
        },
        None => Ok(default),
    }
}

fn duration_from_env_ms(
    env: &HashMap<String, String>,
    key: &str,
    default: Duration,
) -> Result<Duration, ConfigError> {
    match optional(env, key) {
        Some(value) => {
            let millis = value
                .parse::<u64>()
                .map_err(|error| ConfigError::invalid(key, error.to_string()))?;
            Ok(Duration::from_millis(millis))
        }
        None => Ok(default),
    }
}

fn resolve_db_path(env: &HashMap<String, String>, base_dir: &Path) -> Result<PathBuf, ConfigError> {
    if let Some(path) = optional(env, "DB_PATH") {
        return Ok(resolve_path(base_dir, &path));
    }
    if let Some(url) = optional(env, "DATABASE_URL") {
        let raw = url.strip_prefix("file:").unwrap_or(&url);
        let raw = raw.split('?').next().unwrap_or(raw);
        if raw.is_empty() || raw == ":memory:" {
            return Err(ConfigError::invalid(
                "DATABASE_URL",
                "chemin de fichier SQLite attendu",
            ));
        }
        return Ok(resolve_path(base_dir, raw));
    }
    Ok(base_dir.join("data").join("telegram.db"))
}

fn resolve_path(base_dir: &Path, value: &str) -> PathBuf {
    let path = Path::new(value);
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        base_dir.join(path)
    };
    normalize_path(&joined)
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn builds_config_from_legacy_env() {
        let env = map(&[
            ("API_ID", "123456"),
            ("API_HASH", "test-api-hash-placeholder"),
            ("SESSION_STRING", "1BAA"),
            ("DATABASE_URL", "file:../data/telegram.db"),
            ("EXECUTION_POLL_INTERVAL_MS", "5000"),
            ("POLL_SYNC_INTERVAL_MS", "30000"),
            ("CAMPAIGN_SEND_DELAY_MS", "1500"),
            ("LOG_LEVEL", "debug"),
            ("LOG_PRETTY", "true"),
            ("TELEGRAM_AUTOCONNECT", "false"),
        ]);
        let base = Path::new("/srv/app");
        let config = RuntimeConfig::from_map(&env, base).unwrap();
        assert_eq!(config.api_id, 123_456);
        assert_eq!(config.db_path, PathBuf::from("/srv/data/telegram.db"));
        assert_eq!(config.export_dir, PathBuf::from("/srv/data/exports"));
        assert_eq!(config.execution_poll_interval, Duration::from_millis(5000));
        assert_eq!(config.poll_sync_interval, Duration::from_millis(30_000));
        assert_eq!(config.campaign_send_delay, Duration::from_millis(1500));
        assert_eq!(config.log_level, LogLevel::Debug);
        assert!(config.log_pretty);
        assert!(!config.autoconnect);
        assert_eq!(config.service_name, DEFAULT_SERVICE_NAME);
        assert_eq!(config.export_retention, Some(DEFAULT_EXPORT_RETENTION));
        assert_eq!(config.schedule_timezone.name(), "Europe/Paris");
    }

    #[test]
    fn applies_defaults_without_optional_variables() {
        let env = map(&[
            ("API_ID", "42"),
            ("API_HASH", "hash"),
            ("SESSION_STRING", "session"),
        ]);
        let config = RuntimeConfig::from_map(&env, Path::new("/srv/app")).unwrap();
        assert_eq!(config.db_path, PathBuf::from("/srv/app/data/telegram.db"));
        assert_eq!(
            config.execution_poll_interval,
            DEFAULT_EXECUTION_POLL_INTERVAL
        );
        assert_eq!(config.poll_sync_interval, DEFAULT_POLL_SYNC_INTERVAL);
        assert_eq!(config.campaign_send_delay, DEFAULT_CAMPAIGN_SEND_DELAY);
        assert_eq!(config.log_level, LogLevel::Info);
        assert!(config.autoconnect);
    }

    #[test]
    fn session_string_is_optional_without_autoconnect() {
        let env = map(&[
            ("API_ID", "42"),
            ("API_HASH", "hash"),
            ("TELEGRAM_AUTOCONNECT", "false"),
        ]);
        let config = RuntimeConfig::from_map(&env, Path::new("/srv/app")).unwrap();
        assert!(config.session_string.is_none());
        assert!(!config.autoconnect);

        let env = map(&[("API_ID", "42"), ("API_HASH", "hash")]);
        let error = RuntimeConfig::from_map(&env, Path::new("/srv/app")).unwrap_err();
        assert!(matches!(error, ConfigError::Missing(key) if key == "SESSION_STRING"));
    }

    #[test]
    fn validates_ranges_and_required_values() {
        let mut env = map(&[
            ("API_ID", "42"),
            ("API_HASH", "hash"),
            ("SESSION_STRING", "session"),
            ("EXECUTION_POLL_INTERVAL_MS", "999"),
        ]);
        assert!(RuntimeConfig::from_map(&env, Path::new("/srv/app")).is_err());
        env.insert("EXECUTION_POLL_INTERVAL_MS".into(), "1000".into());
        env.insert("POLL_SYNC_INTERVAL_MS".into(), "9999".into());
        assert!(RuntimeConfig::from_map(&env, Path::new("/srv/app")).is_err());
        env.insert("POLL_SYNC_INTERVAL_MS".into(), "10000".into());
        env.insert("LOG_LEVEL".into(), "bavard".into());
        assert!(RuntimeConfig::from_map(&env, Path::new("/srv/app")).is_err());
        env.insert("LOG_LEVEL".into(), "info".into());
        env.insert("API_ID".into(), "0".into());
        assert!(RuntimeConfig::from_map(&env, Path::new("/srv/app")).is_err());
    }

    #[test]
    fn uses_configured_schedule_timezone_and_rejects_unknown() {
        let mut env = map(&[
            ("API_ID", "42"),
            ("API_HASH", "hash"),
            ("SESSION_STRING", "session"),
            ("SCHEDULE_TIMEZONE", "UTC"),
        ]);
        let config = RuntimeConfig::from_map(&env, Path::new("/srv/app")).unwrap();
        assert_eq!(config.schedule_timezone.name(), "UTC");

        env.insert("SCHEDULE_TIMEZONE".into(), "Mars/Olympus".into());
        let error = RuntimeConfig::from_map(&env, Path::new("/srv/app")).unwrap_err();
        assert!(matches!(error, ConfigError::Invalid { key, .. } if key == "SCHEDULE_TIMEZONE"));
    }

    #[test]
    fn rejects_unusable_database_url() {
        let env = map(&[
            ("API_ID", "42"),
            ("API_HASH", "hash"),
            ("SESSION_STRING", "session"),
            ("DATABASE_URL", "file::memory:"),
        ]);
        assert!(RuntimeConfig::from_map(&env, Path::new("/srv/app")).is_err());
    }

    #[test]
    fn redacts_secrets_in_debug_output() {
        let env = map(&[
            ("API_ID", "42"),
            ("API_HASH", "super-secret-hash"),
            ("SESSION_STRING", "super-secret-session"),
        ]);
        let config = RuntimeConfig::from_map(&env, Path::new("/srv/app")).unwrap();
        let debug = format!("{config:?}");
        assert!(!debug.contains("super-secret-hash"));
        assert!(!debug.contains("super-secret-session"));
        assert!(debug.contains("[redacted]"));
    }
}
