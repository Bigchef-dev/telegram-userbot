use std::path::PathBuf;

use anyhow::{Context as _, Result};
use userbot_cli::load_env_with_file;
use userbot_core::config::RuntimeConfig;

/// Point d'entrée minimal : valide la configuration d'environnement.
///
/// Les commandes `start`/`auth` seront ajoutées à l'Étape 3.
fn main() -> Result<()> {
    let mut env_file: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--env-file" {
            env_file = Some(PathBuf::from(
                args.next()
                    .context("--env-file attend un chemin de fichier")?,
            ));
        } else if arg == "--check-config" {
            // Option acceptée pour compatibilité de script ; comportement par défaut.
        } else {
            anyhow::bail!("argument inconnu : {arg}");
        }
    }

    let env = load_env_with_file(env_file.as_deref())?;
    let base = userbot_cli::base_dir()?;
    let config = RuntimeConfig::from_map(&env, &base)?;
    println!(
        "configuration valide : api_id={}, db_path={}, export_dir={}, log_level={}, autoconnect={}, service_name={}",
        config.api_id,
        config.db_path.display(),
        config.export_dir.display(),
        config.log_level,
        config.autoconnect,
        config.service_name
    );
    Ok(())
}
