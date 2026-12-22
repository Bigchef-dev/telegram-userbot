#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use userbot_core::config::{ConfigError, RuntimeConfig};

/// Erreurs du CLI avant l'initialisation du runtime.
#[derive(Debug, thiserror::Error)]
pub enum CliError {
    #[error("répertoire courant indisponible : {0}")]
    CurrentDir(#[from] std::io::Error),
    #[error(transparent)]
    Config(#[from] ConfigError),
}

/// Lit l'environnement du processus et construit la configuration validée.
///
/// C'est le seul endroit où `std::env` est consulté pour la configuration ; le cœur
/// reçoit une carte de variables et un répertoire de base explicites.
pub fn load_runtime_config() -> Result<RuntimeConfig, CliError> {
    let env: HashMap<String, String> = std::env::vars().collect();
    let base_dir = std::env::current_dir()?;
    Ok(RuntimeConfig::from_map(&env, &base_dir)?)
}

/// Construit la configuration depuis une carte et un répertoire explicites (tests).
pub fn config_from_map(
    env: &HashMap<String, String>,
    base_dir: &Path,
) -> Result<RuntimeConfig, CliError> {
    Ok(RuntimeConfig::from_map(env, base_dir)?)
}

/// Charge un fichier `KEY=VALUE` sans expansion, comme `.env`.
pub fn parse_env_file(contents: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in contents.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        let value = value.trim().trim_matches('"').trim_matches('\'');
        map.insert(key.to_owned(), value.to_owned());
    }
    map
}

/// Chargement optionnel d'un fichier `.env` puis de l'environnement (prioritaire).
pub fn load_env_with_file(path: Option<&Path>) -> Result<HashMap<String, String>, CliError> {
    let mut map = HashMap::new();
    if let Some(path) = path {
        let contents = std::fs::read_to_string(path)?;
        map.extend(parse_env_file(&contents));
    }
    map.extend(std::env::vars());
    Ok(map)
}

/// Répertoire courant, utilisé pour résoudre les chemins relatifs de configuration.
pub fn base_dir() -> Result<PathBuf, CliError> {
    Ok(std::env::current_dir()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_env_file_lines() {
        let map = parse_env_file(
            "# commentaire\nAPI_ID=42\nAPI_HASH = \"abc\"\n\nSESSION_STRING='xyz'\ninvalid\n",
        );
        assert_eq!(map.get("API_ID").map(String::as_str), Some("42"));
        assert_eq!(map.get("API_HASH").map(String::as_str), Some("abc"));
        assert_eq!(map.get("SESSION_STRING").map(String::as_str), Some("xyz"));
        assert_eq!(map.len(), 3);
    }

    #[test]
    fn resolves_database_url_relative_to_base_dir() {
        let mut env = HashMap::new();
        env.insert("API_ID".into(), "42".into());
        env.insert("API_HASH".into(), "hash".into());
        env.insert("SESSION_STRING".into(), "session".into());
        env.insert("DATABASE_URL".into(), "file:../data/telegram.db".into());
        let config = config_from_map(&env, Path::new("/srv/app")).unwrap();
        assert_eq!(
            config.db_path,
            PathBuf::from("/srv/data/telegram.db"),
            "DATABASE_URL relatif converti en chemin absolu"
        );
    }
}
