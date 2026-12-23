//! Écriture des fichiers d'export : répertoire injecté, nom horodaté, purge de rétention.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::io::AsyncWriteExt as _;

use crate::config::RuntimeConfig;
use crate::error::CoreError;
use crate::time::TimestampMillis;

const MAX_NAME_ATTEMPTS: u32 = 100;
const EXPORT_EXTENSIONS: [&str; 2] = ["vcf", "csv"];

/// Gestionnaire de fichiers d'export pour un répertoire donné.
pub struct ExportFiles {
    dir: PathBuf,
    retention: Option<Duration>,
}

impl ExportFiles {
    pub fn new(dir: PathBuf, retention: Option<Duration>) -> Self {
        Self { dir, retention }
    }

    /// Reprend `EXPORT_DIR` et `EXPORT_RETENTION_DAYS` de la configuration.
    pub fn from_config(config: &RuntimeConfig) -> Self {
        Self::new(config.export_dir.clone(), config.export_retention)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn retention(&self) -> Option<Duration> {
        self.retention
    }

    /// Écrit `contents` dans `{prefix}-YYYYMMDD-HHMMSS.{extension}` sous le répertoire
    /// d'export (suffixe `-2`, `-3`… en cas de collision). Permissions 0600 sur Unix.
    pub async fn write(
        &self,
        prefix: &str,
        extension: &str,
        contents: &[u8],
        now: TimestampMillis,
    ) -> Result<PathBuf, CoreError> {
        tokio::fs::create_dir_all(&self.dir).await?;
        let stamp = filename_stamp(now);
        for attempt in 0..=MAX_NAME_ATTEMPTS {
            let name = if attempt == 0 {
                format!("{prefix}-{stamp}.{extension}")
            } else {
                format!("{prefix}-{stamp}-{attempt}.{extension}")
            };
            let path = self.dir.join(name);
            match tokio::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .await
            {
                Ok(mut file) => {
                    file.write_all(contents).await?;
                    file.flush().await?;
                    restrict_permissions(&path).await;
                    return Ok(path);
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
        Err(CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!(
                "impossible de créer un nom de fichier d'export libre dans {}",
                self.dir.display()
            ),
        )))
    }

    /// Supprime les exports (`.vcf`, `.csv`) plus vieux que la rétention configurée.
    ///
    /// Sans rétention (`None`), ne supprime rien. Retourne le nombre de fichiers retirés.
    pub async fn purge_expired(&self, now: TimestampMillis) -> Result<usize, CoreError> {
        let Some(retention) = self.retention else {
            return Ok(0);
        };
        let retention_ms = i64::try_from(retention.as_millis()).unwrap_or(i64::MAX);
        let cutoff = TimestampMillis(now.0.saturating_sub(retention_ms));
        let mut entries = match tokio::fs::read_dir(&self.dir).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error.into()),
        };
        let mut removed = 0usize;
        while let Some(entry) = entries.next_entry().await? {
            let path = entry.path();
            let is_export = path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| EXPORT_EXTENSIONS.contains(&extension));
            if !is_export {
                continue;
            }
            let metadata = entry.metadata().await?;
            if !metadata.is_file() {
                continue;
            }
            let modified = metadata
                .modified()
                .map(TimestampMillis::from_system_time)
                .unwrap_or(now);
            if modified < cutoff {
                tokio::fs::remove_file(&path).await?;
                removed += 1;
            }
        }
        Ok(removed)
    }
}

/// Horodatage de nom de fichier : `20261223-022200` (UTC, triable lexicalement).
fn filename_stamp(now: TimestampMillis) -> String {
    let basic = now.to_utc_basic();
    let trimmed = basic.trim_end_matches('Z');
    match trimmed.split_once('T') {
        Some((date, time)) => format!("{date}-{time}"),
        None => trimmed.to_owned(),
    }
}

#[cfg(unix)]
async fn restrict_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    if let Ok(metadata) = tokio::fs::metadata(path).await {
        let mut permissions = metadata.permissions();
        permissions.set_mode(0o600);
        let _ = tokio::fs::set_permissions(path, permissions).await;
    }
}

#[cfg(not(unix))]
async fn restrict_permissions(_path: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("userbot-export-{tag}-{}", uuid::Uuid::new_v4()))
    }

    async fn cleanup(dir: &Path) {
        let _ = tokio::fs::remove_dir_all(dir).await;
    }

    #[tokio::test]
    async fn writes_timestamped_file_and_handles_collisions() {
        let dir = temp_dir("write");
        let files = ExportFiles::new(dir.clone(), None);
        let now = TimestampMillis::parse_rfc3339("2026-12-23T02:22:00Z").unwrap();

        let first = files.write("contacts", "vcf", b"data", now).await.unwrap();
        assert_eq!(first.file_name().unwrap(), "contacts-20261223-022200.vcf");
        assert_eq!(tokio::fs::read(&first).await.unwrap(), b"data");

        let second = files.write("contacts", "vcf", b"data2", now).await.unwrap();
        assert_eq!(
            second.file_name().unwrap(),
            "contacts-20261223-022200-1.vcf"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&first).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        cleanup(&dir).await;
    }

    #[tokio::test]
    async fn purge_removes_only_expired_export_files() {
        let dir = temp_dir("purge");
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let now = TimestampMillis::parse_rfc3339("2026-12-23T02:22:00Z").unwrap();
        let old = dir.join("contacts-vieux.vcf");
        let fresh = dir.join("contacts-recent.vcf");
        let other = dir.join("notes.txt");
        tokio::fs::write(&old, b"old").await.unwrap();
        tokio::fs::write(&fresh, b"fresh").await.unwrap();
        tokio::fs::write(&other, b"keep").await.unwrap();
        // `std::fs::File::set_modified` pour vieillir le fichier (Rust 1.75+).
        let ten_days_ago = std::time::SystemTime::now() - Duration::from_secs(10 * 86_400);
        let handle = std::fs::File::options().write(true).open(&old).unwrap();
        handle.set_modified(ten_days_ago).unwrap();
        drop(handle);

        let files = ExportFiles::new(dir.clone(), Some(Duration::from_secs(7 * 86_400)));
        let removed = files.purge_expired(now).await.unwrap();
        assert_eq!(removed, 1);
        assert!(!old.exists());
        assert!(fresh.exists());
        assert!(other.exists());

        // Sans rétention, rien n'est supprimé.
        let no_retention = ExportFiles::new(dir.clone(), None);
        assert_eq!(no_retention.purge_expired(now).await.unwrap(), 0);
        assert!(fresh.exists());

        // Répertoire absent : pas d'erreur.
        let missing = ExportFiles::new(dir.join("absent"), Some(Duration::from_secs(1)));
        assert_eq!(missing.purge_expired(now).await.unwrap(), 0);

        cleanup(&dir).await;
    }

    #[test]
    fn formats_filename_stamps_in_utc() {
        assert_eq!(
            filename_stamp(TimestampMillis::parse_rfc3339("2026-12-23T02:22:00Z").unwrap()),
            "20261223-022200"
        );
        assert_eq!(
            filename_stamp(TimestampMillis::parse_rfc3339("2026-07-15T16:00:00Z").unwrap()),
            "20260715-160000"
        );
    }
}
