use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::{Parser, Subcommand};
use userbot_cli::load_env_with_file;
use userbot_core::commands::{CommandContext, CommandService};
use userbot_core::config::RuntimeConfig;
use userbot_core::domain::{ChatId, MessageId, TelegramUserId};

#[derive(Parser)]
#[command(name = "userbot-cli", about = "CLI headless du userbot Telegram")]
struct Cli {
    /// Fichier .env optionnel (KEY=VALUE, sans expansion)
    #[arg(long, global = true)]
    env_file: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Valide la configuration d'environnement (sans réseau)
    CheckConfig,
    /// Simule une commande utilisateur (ex. ".help") sans Telegram
    Command {
        /// Texte de la commande, point initial compris
        text: String,
        /// Affiche la réponse complète en JSON (texte + entités)
        #[arg(long)]
        json: bool,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match &cli.command {
        Command::CheckConfig => check_config(cli.env_file.as_deref()),
        Command::Command { text, json } => simulate_command(text, *json).await,
    }
}

fn check_config(env_file: Option<&Path>) -> Result<()> {
    let env = load_env_with_file(env_file)?;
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

async fn simulate_command(text: &str, json: bool) -> Result<()> {
    let service = CommandService::with_defaults();
    let context = CommandContext {
        user_id: TelegramUserId(0),
        chat_id: ChatId(0),
        message_id: MessageId(0),
        reply: None,
        entities: Vec::new(),
        raw_text: String::new(),
    };
    let reply = service.dispatch(text, &context).await;
    if json {
        println!("{}", serde_json::to_string_pretty(&reply)?);
    } else {
        println!("{}", reply.text);
    }
    Ok(())
}
