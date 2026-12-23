use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context as _, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use grammers_client::SignInError;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, BufReader};
use userbot_core::CoreError;
use userbot_core::commands::{
    CommandContext, CommandService, HelpCommandHandler, ReminderCommandHandler,
    UncibleCommandHandler,
};
use userbot_core::config::{LogLevel, RuntimeConfig};
use userbot_core::domain::{
    ChatId, Entity, MessageId, OptionBytes, SendFileRequest, SendMessageRequest, TelegramError,
};
use userbot_core::services::{
    ExecutionScheduler, PollSyncScheduler, PollSyncService, ReminderService, run_periodic,
};
use userbot_core::telegram::utf16::utf16_len;
use userbot_core::telegram::{
    FileSessionStore, GrammersGateway, PersistentSession, SessionBlob, SessionStore,
    TelegramGateway, import_teleproto_session_string,
};

#[derive(Parser)]
#[command(name = "poc-mtproto", about = "POC MTProto — Étape 0")]
struct Cli {
    #[arg(long, global = true)]
    env_file: Option<PathBuf>,

    #[arg(long, global = true)]
    session: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// SESSION_STRING (env)
    ImportSession {
        #[arg(long)]
        check: bool,
    },
    /// phone -> code -> 2FA.
    Auth,
    Me,
    Profile {
        user_id: i64,
    },
    Listen {
        #[arg(long)]
        include_incoming: bool,
        #[arg(long)]
        self_ping: Option<String>,
        #[arg(long, default_value_t = 1)]
        self_ping_count: u32,
        #[arg(long, default_value_t = 3000)]
        self_ping_interval_ms: u64,
        #[arg(long, allow_hyphen_values = true)]
        self_ping_chat: Option<i64>,
        /// Répond aux messages `.commande` sortants via le CommandService
        #[arg(long)]
        reply_commands: bool,
    },
    PollInspect {
        #[arg(allow_hyphen_values = true)]
        chat_id: i64,
        message_id: i32,
    },
    PollVotes {
        #[arg(allow_hyphen_values = true)]
        chat_id: i64,
        message_id: i32,
        #[arg(long)]
        option_base64: Option<String>,
        #[arg(long)]
        all: bool,
        #[arg(long)]
        show_profiles: bool,
    },
    Participants {
        #[arg(allow_hyphen_values = true)]
        chat_id: i64,
        #[arg(long)]
        show_profiles: bool,
    },
    Dm {
        #[arg(allow_hyphen_values = true)]
        chat_id: i64,
        text: String,
        #[arg(long)]
        reply_to: Option<i32>,
        #[arg(long)]
        no_link_preview: bool,
        #[arg(long)]
        entities_file: Option<PathBuf>,
    },
    Export {
        #[arg(allow_hyphen_values = true)]
        chat_id: i64,
        #[arg(long)]
        reply_to: Option<i32>,
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Exporte des contacts en vCard 4.0 (.vcf) : carnet Telegram, participants ou votants
    ExportContacts {
        /// Chat source (participants du chat, ou sondage avec --poll-message-id)
        #[arg(allow_hyphen_values = true)]
        chat_id: Option<i64>,
        /// Message du sondage dont exporter les votants
        #[arg(long)]
        poll_message_id: Option<i32>,
        /// Option du sondage (base64, ex. MA==)
        #[arg(long)]
        option_base64: Option<String>,
        /// Exporte les votants de toutes les options du sondage
        #[arg(long)]
        all_options: bool,
        /// Désactive la bio Telegram (NOTE) — activée par défaut via users.getFullUser
        #[arg(long)]
        without_bio: bool,
        /// Désactive les groupes en commun (CATEGORIES) — activés par défaut
        #[arg(long)]
        without_groups: bool,
        /// Nombre maximal de groupes en commun par contact (3 par défaut)
        #[arg(long, default_value_t = userbot_core::export::DEFAULT_MAX_GROUPS)]
        max_groups: usize,
        /// Chemin de sortie explicite (sinon EXPORT_DIR horodaté)
        #[arg(long)]
        output: Option<PathBuf>,
        /// N'écrit aucun fichier, affiche seulement le résumé
        #[arg(long)]
        dry_run: bool,
    },
    Link {
        #[arg(allow_hyphen_values = true)]
        chat_id: i64,
        message_id: i32,
    },
    PollSelfTest {
        #[arg(long, default_value = "POC sondage")]
        question: String,
    },
    Flood {
        #[arg(allow_hyphen_values = true)]
        chat_id: i64,
        #[arg(long, default_value_t = 20)]
        calls: u32,
        #[arg(long, default_value_t = 300)]
        interval_ms: u64,
    },
}

struct EnvMap {
    values: HashMap<String, String>,
}

impl EnvMap {
    fn load(path: Option<&Path>) -> Result<Self> {
        let mut values: HashMap<String, String> = std::env::vars().collect();
        if let Some(path) = path {
            let content = std::fs::read_to_string(path)
                .with_context(|| format!("lecture du fichier env {}", path.display()))?;
            for raw_line in content.lines() {
                let line = raw_line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let line = line.strip_prefix("export ").unwrap_or(line);
                let Some((key, value)) = line.split_once('=') else {
                    continue;
                };
                let key = key.trim();
                let value = value.trim().trim_matches('"').trim_matches('\'').to_owned();
                if !key.is_empty() {
                    values.insert(key.to_owned(), value);
                }
            }
        }
        Ok(Self { values })
    }

    fn values_clone(&self) -> HashMap<String, String> {
        self.values.clone()
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.values
            .get(key)
            .map(String::as_str)
            .filter(|value| !value.trim().is_empty())
    }

    fn require(&self, key: &str) -> Result<String> {
        self.get(key)
            .map(ToOwned::to_owned)
            .ok_or_else(|| anyhow!("variable {key} manquante"))
    }
}

struct SessionContext {
    env: EnvMap,
    session_path: PathBuf,
    session: Arc<PersistentSession>,
}

impl SessionContext {
    async fn load(cli: &Cli) -> Result<Self> {
        let env = EnvMap::load(cli.env_file.as_deref())?;
        let session_path = cli
            .session
            .clone()
            .or_else(|| env.get("POC_SESSION_PATH").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("poc.session.json"));
        let store: Arc<dyn SessionStore> = Arc::new(FileSessionStore::new(&session_path));
        let session = PersistentSession::load(store)
            .await
            .map_err(core_to_anyhow)?;
        Ok(Self {
            env,
            session_path,
            session: Arc::new(session),
        })
    }

    fn api_id(&self) -> Result<i32> {
        let raw = self.env.require("API_ID")?;
        let parsed = raw
            .trim()
            .parse::<i32>()
            .with_context(|| "API_ID doit être un entier")?;
        if parsed <= 0 {
            bail!("API_ID doit être positif");
        }
        Ok(parsed)
    }

    fn api_hash(&self) -> Result<String> {
        self.env.require("API_HASH")
    }

    async fn connect(&self) -> Result<GrammersGateway> {
        GrammersGateway::connect(self.api_id()?, Arc::clone(&self.session))
            .await
            .map_err(telegram_to_anyhow)
    }
}

fn core_to_anyhow(error: CoreError) -> anyhow::Error {
    anyhow!(error)
}

fn telegram_to_anyhow(error: TelegramError) -> anyhow::Error {
    anyhow!(error)
}

fn emit(value: Value) -> Result<()> {
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    writeln!(lock, "{}", serde_json::to_string(&value)?)?;
    lock.flush()?;
    Ok(())
}

async fn read_line(reader: &mut BufReader<tokio::io::Stdin>, prompt: &str) -> Result<String> {
    eprint!("{prompt}");
    std::io::stderr().flush()?;
    let mut line = String::new();
    let read = reader.read_line(&mut line).await?;
    if read == 0 {
        bail!("entrée standard fermée");
    }
    Ok(line.trim().to_owned())
}

async fn ensure_authorized(gateway: &GrammersGateway) -> Result<()> {
    if !gateway.is_authorized().await.map_err(telegram_to_anyhow)? {
        bail!("session non autorisée : lancez `auth` ou `import-session`");
    }
    Ok(())
}

fn resolve_session_path(cli: &Cli, env: &EnvMap) -> PathBuf {
    cli.session
        .clone()
        .or_else(|| env.get("POC_SESSION_PATH").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("poc.session.json"))
}

async fn cmd_import_session(cli: &Cli, check: bool) -> Result<()> {
    let env = EnvMap::load(cli.env_file.as_deref())?;
    let session_path = resolve_session_path(cli, &env);
    let session_string = env.require("SESSION_STRING")?;
    let data = import_teleproto_session_string(&session_string).map_err(core_to_anyhow)?;
    let blob = SessionBlob::from_session_data(&data).map_err(core_to_anyhow)?;
    let store = FileSessionStore::new(&session_path);
    store.save(&blob).await.map_err(core_to_anyhow)?;

    emit(json!({
        "imported": true,
        "session_path": session_path,
        "home_dc": data.home_dc,
        "dc_options": data.dc_options.len(),
        "blob_bytes": blob.as_bytes().len(),
    }))?;

    if check {
        let ctx = SessionContext::load(cli).await?;
        let gateway = ctx.connect().await?;
        let authorized = gateway.is_authorized().await.map_err(telegram_to_anyhow)?;
        let self_id = if authorized {
            gateway.self_id().await.map_err(telegram_to_anyhow)?
        } else {
            None
        };
        let profile = if authorized {
            Some(gateway.get_me().await.map_err(telegram_to_anyhow)?)
        } else {
            None
        };
        emit(json!({
            "authorized": authorized,
            "self_id": self_id.map(|id| id.0),
            "display_name": profile.as_ref().and_then(|p| p.display_name.clone()),
            "username": profile.as_ref().and_then(|p| p.username.clone()),
        }))?;
        let _ = gateway.disconnect().await;
    }
    Ok(())
}

async fn cmd_auth(cli: &Cli) -> Result<()> {
    let ctx = SessionContext::load(cli).await?;
    let gateway = ctx.connect().await?;
    if gateway.is_authorized().await.map_err(telegram_to_anyhow)? {
        emit(json!({"authorized": true, "already": true}))?;
        return Ok(());
    }

    let api_hash = ctx.api_hash()?;
    let client = gateway.raw_client();
    let mut reader = BufReader::new(tokio::io::stdin());

    let phone = read_line(&mut reader, "Numéro Telegram (+33...) : ").await?;
    let token = client
        .request_login_code(&phone, &api_hash)
        .await
        .map_err(|error| anyhow!("request_login_code : {error}"))?;

    let code = read_line(&mut reader, "Code reçu dans Telegram : ").await?;
    match client.sign_in(&token, &code).await {
        Ok(_) => {}
        Err(SignInError::PasswordRequired(password_token)) => {
            let hint = password_token.hint().unwrap_or("").to_owned();
            let prompt = if hint.is_empty() {
                "Mot de passe 2FA : ".to_owned()
            } else {
                format!("Mot de passe 2FA (indice : {hint}) : ")
            };
            let password = read_line(&mut reader, &prompt).await?;
            client
                .check_password(password_token, password.as_bytes())
                .await
                .map_err(|error| anyhow!("vérification du mot de passe 2FA : {error}"))?;
        }
        Err(SignInError::InvalidCode) => bail!("code de connexion invalide"),
        Err(SignInError::SignUpRequired) => {
            bail!("inscription requise : créez le compte avec un client officiel")
        }
        Err(SignInError::InvalidPassword(_)) => bail!("mot de passe 2FA invalide"),
        Err(SignInError::Other(error)) => bail!("échec de connexion : {error}"),
    }

    let self_id = gateway.self_id().await.map_err(telegram_to_anyhow)?;
    ctx.session
        .persist_now()
        .await
        .map_err(|error| anyhow!(error))?;
    emit(json!({
        "authorized": true,
        "self_id": self_id.map(|id| id.0),
        "session_path": ctx.session_path,
    }))?;
    Ok(())
}

async fn cmd_me(cli: &Cli) -> Result<()> {
    let ctx = SessionContext::load(cli).await?;
    let gateway = ctx.connect().await?;
    ensure_authorized(&gateway).await?;
    let profile = gateway.get_me().await.map_err(telegram_to_anyhow)?;
    let self_id = gateway.self_id().await.map_err(telegram_to_anyhow)?;
    emit(json!({
        "self_id": self_id.map(|id| id.0),
        "display_name": profile.display_name,
        "username": profile.username,
    }))
}

async fn cmd_profile(cli: &Cli, user_id: i64) -> Result<()> {
    let ctx = SessionContext::load(cli).await?;
    let gateway = ctx.connect().await?;
    ensure_authorized(&gateway).await?;
    let profile = gateway
        .get_profile(userbot_core::domain::TelegramUserId(user_id))
        .await
        .map_err(telegram_to_anyhow)?;
    emit(json!({
        "user_id": user_id,
        "found": profile.is_some(),
        "display_name": profile.as_ref().and_then(|profile| profile.display_name.clone()),
        "username": profile.as_ref().and_then(|profile| profile.username.clone()),
    }))
}

/// Services du listener : commandes, synchro des votants et exécution des envois dus.
struct ListenerServices {
    commands: CommandService,
    poll_sync: Arc<PollSyncScheduler>,
    execution: Arc<ExecutionScheduler>,
    poll_sync_interval: std::time::Duration,
    execution_interval: std::time::Duration,
}

/// Construit les services du listener avec les handlers disponibles pour le POC.
///
/// Le POC ne publie pas de configuration : il dérive `RuntimeConfig` de l'environnement
/// du fichier `--env-file`, ouvre la base indiquée et y applique les migrations.
fn runtime_config_from_env(env: &EnvMap) -> Result<RuntimeConfig> {
    let base = std::env::current_dir()?;
    let mut values = env.values_clone();
    // La session est gérée par le POC lui-même (fichier `--session`).
    values.insert("TELEGRAM_AUTOCONNECT".to_owned(), "false".to_owned());
    RuntimeConfig::from_map(&values, &base).map_err(|error| core_to_anyhow(CoreError::from(error)))
}

async fn build_listener_services(
    env: &EnvMap,
    gateway: Arc<dyn TelegramGateway>,
) -> Result<ListenerServices> {
    let config = runtime_config_from_env(env)?;
    let pool = userbot_core::db::connect(&config.db_path)
        .await
        .map_err(core_to_anyhow)?;
    userbot_core::db::run_migrations(&pool)
        .await
        .map_err(core_to_anyhow)?;
    let clock = userbot_core::clock::Clock::system();
    let reminders = Arc::new(ReminderService::new(
        pool.clone(),
        gateway.clone(),
        clock.clone(),
        config.schedule_timezone.clone(),
    ));
    let execution = Arc::new(ExecutionScheduler::new(Arc::clone(reminders.execution())));
    Ok(ListenerServices {
        commands: CommandService::new(vec![
            Arc::new(HelpCommandHandler),
            Arc::new(ReminderCommandHandler::new(reminders.clone())),
            Arc::new(UncibleCommandHandler::new(reminders)),
        ]),
        poll_sync: Arc::new(PollSyncScheduler::new(Arc::new(PollSyncService::new(
            pool, gateway, clock,
        )))),
        execution,
        poll_sync_interval: config.poll_sync_interval,
        execution_interval: config.execution_poll_interval,
    })
}

async fn cmd_listen(
    cli: &Cli,
    include_incoming: bool,
    self_ping: Option<&str>,
    self_ping_count: u32,
    self_ping_interval_ms: u64,
    self_ping_chat: Option<i64>,
    reply_commands: bool,
) -> Result<()> {
    let ctx = SessionContext::load(cli).await?;
    let gateway = Arc::new(ctx.connect().await?);
    ensure_authorized(&gateway).await?;
    let mut receiver = gateway.incoming();
    let services = if reply_commands {
        let gateway_dyn: Arc<dyn TelegramGateway> = gateway.clone();
        Some(build_listener_services(&ctx.env, gateway_dyn).await?)
    } else {
        None
    };
    let command_service = services.as_ref().map(|services| &services.commands);
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let poll_sync_task = services.as_ref().map(|services| {
        let scheduler = Arc::clone(&services.poll_sync);
        let interval = services.poll_sync_interval;
        let shutdown = shutdown_rx.clone();
        tokio::spawn(run_periodic(interval, shutdown, move || {
            let scheduler = Arc::clone(&scheduler);
            async move {
                match scheduler.tick().await {
                    Ok(totals) if totals.changed() => {
                        let _ = emit(json!({
                            "poll_sync": {
                                "added": totals.added,
                                "removed": totals.removed,
                                "reactivated": totals.reactivated,
                                "failed": totals.failed,
                            }
                        }));
                    }
                    Ok(totals) if totals.failed > 0 => {
                        eprintln!("poll-sync : {} échec(s)", totals.failed);
                    }
                    Ok(_) => {}
                    Err(error) => eprintln!("poll-sync échoué : {error}"),
                }
            }
        }))
    });
    let execution_task = services.as_ref().map(|services| {
        let scheduler = Arc::clone(&services.execution);
        let interval = services.execution_interval;
        let shutdown = shutdown_rx.clone();
        tokio::spawn(run_periodic(interval, shutdown, move || {
            let scheduler = Arc::clone(&scheduler);
            async move {
                match scheduler.tick().await {
                    Ok(tick) if tick.changed() => {
                        let _ = emit(json!({
                            "execution_tick": {
                                "processed": tick.processed,
                                "failed": tick.failed,
                            }
                        }));
                    }
                    Ok(_) => {}
                    Err(error) => eprintln!("exécution échouée : {error}"),
                }
            }
        }))
    });
    emit(json!({
        "listening": true,
        "include_incoming": include_incoming,
        "reply_commands": reply_commands,
    }))?;

    if let Some(text) = self_ping {
        let self_id = gateway
            .self_id()
            .await
            .map_err(telegram_to_anyhow)?
            .ok_or_else(|| anyhow!("identifiant du compte indisponible"))?;
        let text = text.to_owned();
        let count = self_ping_count.max(1);
        let interval = std::time::Duration::from_millis(self_ping_interval_ms);
        let send_gateway = Arc::clone(&gateway);
        tokio::spawn(async move {
            for index in 1..=count {
                tokio::time::sleep(interval).await;
                let entities = vec![Entity::new("MessageEntityBold", 0, utf16_len(&text) as i32)];
                let message_text = if text.starts_with('.') {
                    text.clone()
                } else {
                    format!("{text} #{index}")
                };
                let request = SendMessageRequest {
                    chat_id: ChatId(self_ping_chat.unwrap_or(self_id.0)),
                    text: message_text,
                    entities,
                    reply_to: None,
                    link_preview: false,
                };
                match send_gateway.send_message(request).await {
                    Ok(sent) => eprintln!("self-ping {index}/{count} message_id={}", sent.id.0),
                    Err(error) => eprintln!("self-ping {index}/{count} échoué : {error}"),
                }
            }
        });
    }

    let shutdown = tokio::signal::ctrl_c();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            _ = &mut shutdown => break,
            received = receiver.recv() => {
                match received {
                    Ok(message) => {
                        if !message.outgoing && !include_incoming {
                            continue;
                        }
                        let entities = serde_json::to_value(&message.entities)?;
                        let reply = message.reply.as_ref().map(|reply| {
                            json!({
                                "message_id": reply.message_id.map(|id| id.0),
                                "poll_option_base64": reply.poll_option.as_ref().map(OptionBytes::to_base64),
                            })
                        });
                        emit(json!({
                            "chat_id": message.chat_id.0,
                            "sender_id": message.sender_id.0,
                            "message_id": message.message_id.0,
                            "outgoing": message.outgoing,
                            "raw_text": message.raw_text,
                            "entities": entities,
                            "reply": reply,
                        }))?;
                        if let Some(command_service) = command_service
                            && message.outgoing
                        {
                            let text = message.raw_text.trim();
                            if text.starts_with('.') {
                                let context = CommandContext::from_message(&message);
                                let reply = command_service.dispatch(text, &context).await;
                                let request = SendMessageRequest {
                                    chat_id: message.chat_id,
                                    text: reply.text,
                                    entities: reply.entities,
                                    reply_to: Some(message.message_id),
                                    link_preview: false,
                                };
                                match gateway.send_message(request).await {
                                    Ok(sent) => eprintln!(
                                        "commande traitée, réponse message_id={}",
                                        sent.id.0
                                    ),
                                    Err(error) => {
                                        eprintln!("réponse de commande échouée : {error}");
                                    }
                                }
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                        emit(json!({"warning": "updates lagged", "skipped": skipped}))?;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
    let _ = shutdown_tx.send(true);
    if let Some(task) = poll_sync_task {
        let _ = task.await;
    }
    if let Some(task) = execution_task {
        let _ = task.await;
    }
    Ok(())
}

async fn cmd_poll_inspect(cli: &Cli, chat_id: i64, message_id: i32) -> Result<()> {
    let ctx = SessionContext::load(cli).await?;
    let gateway = ctx.connect().await?;
    ensure_authorized(&gateway).await?;
    let snapshot = gateway
        .get_poll_message(ChatId(chat_id), MessageId(message_id))
        .await
        .map_err(telegram_to_anyhow)?;
    match snapshot {
        Some(snapshot) => {
            let options: Vec<Value> = snapshot
                .options
                .iter()
                .map(|option| {
                    json!({
                        "option_base64": option.option.to_base64(),
                        "option_bytes": option.option.0,
                        "text": option.text,
                    })
                })
                .collect();
            emit(json!({
                "found": true,
                "poll_id": snapshot.poll_id,
                "question": snapshot.question,
                "public_voters": snapshot.public_voters,
                "closed": snapshot.closed,
                "multiple_choice": snapshot.multiple_choice,
                "quiz": snapshot.quiz,
                "options": options,
            }))
        }
        None => emit(json!({"found": false})),
    }
}

async fn cmd_poll_votes(
    cli: &Cli,
    chat_id: i64,
    message_id: i32,
    option_base64: Option<String>,
    all: bool,
    show_profiles: bool,
) -> Result<()> {
    let ctx = SessionContext::load(cli).await?;
    let gateway = ctx.connect().await?;
    ensure_authorized(&gateway).await?;
    let chat_id = ChatId(chat_id);
    let message_id = MessageId(message_id);

    let voters = if all {
        let snapshot = gateway
            .get_poll_message(chat_id, message_id)
            .await
            .map_err(telegram_to_anyhow)?
            .ok_or_else(|| anyhow!("sondage introuvable"))?;
        let options: Vec<OptionBytes> = snapshot
            .options
            .iter()
            .map(|option| option.option.clone())
            .collect();
        gateway
            .get_poll_voters_all(chat_id, message_id, &options)
            .await
            .map_err(telegram_to_anyhow)?
    } else {
        let option = OptionBytes::from_base64(
            option_base64
                .as_deref()
                .ok_or_else(|| anyhow!("--option-base64 ou --all requis"))?,
        )
        .map_err(telegram_to_anyhow)?;
        gateway
            .get_poll_voters(chat_id, message_id, option)
            .await
            .map_err(telegram_to_anyhow)?
    };

    match voters {
        Some(voters) => {
            let mut ids: Vec<i64> = voters.voters.keys().map(|id| id.0).collect();
            ids.sort_unstable();
            let profiles = if show_profiles {
                let mut list: Vec<Value> = voters
                    .voters
                    .iter()
                    .map(|(id, profile)| {
                        json!({
                            "user_id": id.0,
                            "username": profile.username,
                            "display_name": profile.display_name,
                        })
                    })
                    .collect();
                list.sort_by_key(|value| value.get("user_id").and_then(Value::as_i64));
                Some(list)
            } else {
                None
            };
            emit(json!({
                "found": true,
                "count": voters.voters.len(),
                "pages": voters.pages,
                "user_ids": ids,
                "profiles": profiles,
            }))
        }
        None => emit(json!({
            "found": false,
            "reason": "sondage anonyme, permission manquante ou pagination incomplète",
        })),
    }
}

async fn cmd_participants(cli: &Cli, chat_id: i64, show_profiles: bool) -> Result<()> {
    let ctx = SessionContext::load(cli).await?;
    let gateway = ctx.connect().await?;
    ensure_authorized(&gateway).await?;
    let audience = gateway
        .get_chat_audience(ChatId(chat_id))
        .await
        .map_err(telegram_to_anyhow)?;
    let mut ids: Vec<i64> = audience.members.keys().map(|id| id.0).collect();
    ids.sort_unstable();
    let profiles = if show_profiles {
        let mut list: Vec<Value> = audience
            .members
            .values()
            .map(|member| {
                json!({
                    "user_id": member.user_id.0,
                    "username": member.profile.username,
                    "display_name": member.profile.display_name,
                })
            })
            .collect();
        list.sort_by_key(|value| value.get("user_id").and_then(Value::as_i64));
        Some(list)
    } else {
        None
    };
    emit(json!({
        "total": audience.total,
        "complete": audience.complete,
        "count": audience.members.len(),
        "user_ids": ids,
        "profiles": profiles,
    }))
}

fn parse_entities_file(path: Option<&Path>) -> Result<Vec<Entity>> {
    let Some(path) = path else {
        return Ok(Vec::new());
    };
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("lecture des entités {}", path.display()))?;
    let entities: Vec<Entity> = serde_json::from_str(&content)
        .with_context(|| format!("JSON d'entités invalide {}", path.display()))?;
    Ok(entities)
}

async fn cmd_dm(
    cli: &Cli,
    chat_id: i64,
    text: String,
    reply_to: Option<i32>,
    no_link_preview: bool,
    entities_file: Option<PathBuf>,
) -> Result<()> {
    let ctx = SessionContext::load(cli).await?;
    let gateway = ctx.connect().await?;
    ensure_authorized(&gateway).await?;
    let entities = parse_entities_file(entities_file.as_deref())?;
    let sent = gateway
        .send_message(SendMessageRequest {
            chat_id: ChatId(chat_id),
            text,
            entities,
            reply_to: reply_to.map(MessageId),
            link_preview: !no_link_preview,
        })
        .await
        .map_err(telegram_to_anyhow)?;
    emit(json!({"sent": true, "message_id": sent.id.0}))
}

async fn cmd_export(
    cli: &Cli,
    chat_id: i64,
    reply_to: Option<i32>,
    file: Option<PathBuf>,
) -> Result<()> {
    let path = match file {
        Some(path) => path,
        None => {
            let dir = std::env::temp_dir();
            let path = dir.join(format!("poc-export-{}.csv", std::process::id()));
            let content = "userId,username,displayName,lastError\n1,\"a;b\",\"ligne1\nligne2\",\"il a dit \"\"bonjour\"\"\"\n";
            std::fs::write(&path, content)
                .with_context(|| format!("écriture CSV {}", path.display()))?;
            path
        }
    };
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "export.csv".to_owned());

    let ctx = SessionContext::load(cli).await?;
    let gateway = ctx.connect().await?;
    ensure_authorized(&gateway).await?;
    let sent = gateway
        .send_file(SendFileRequest {
            chat_id: ChatId(chat_id),
            path: path.clone(),
            caption: Some(format!("Export CSV POC : {file_name}")),
            reply_to: reply_to.map(MessageId),
        })
        .await
        .map_err(telegram_to_anyhow)?;
    emit(json!({
        "sent": true,
        "message_id": sent.id.0,
        "file": path,
    }))
}

struct ExportContactsRequest {
    chat_id: Option<i64>,
    poll_message_id: Option<i32>,
    option_base64: Option<String>,
    all_options: bool,
    with_bio: bool,
    with_groups: bool,
    max_groups: usize,
    output: Option<PathBuf>,
    dry_run: bool,
}

async fn cmd_export_contacts(cli: &Cli, request: ExportContactsRequest) -> Result<()> {
    let ctx = SessionContext::load(cli).await?;
    let config = runtime_config_from_env(&ctx.env)?;
    let gateway = ctx.connect().await?;
    ensure_authorized(&gateway).await?;
    let self_id = gateway.self_id().await.map_err(telegram_to_anyhow)?;
    let now = userbot_core::time::TimestampMillis::now();

    let (mut selection, source) = match (
        request.chat_id,
        request.poll_message_id,
        request.option_base64.as_deref(),
        request.all_options,
    ) {
        (Some(chat_id), Some(message_id), option, all) if option.is_some() || all => {
            let chat_id = ChatId(chat_id);
            let message_id = MessageId(message_id);
            let voters = if all {
                let snapshot = gateway
                    .get_poll_message(chat_id, message_id)
                    .await
                    .map_err(telegram_to_anyhow)?
                    .ok_or_else(|| anyhow!("sondage introuvable"))?;
                let options: Vec<OptionBytes> = snapshot
                    .options
                    .into_iter()
                    .map(|option| option.option)
                    .collect();
                gateway
                    .get_poll_voters_all(chat_id, message_id, &options)
                    .await
                    .map_err(telegram_to_anyhow)?
            } else {
                let option = OptionBytes::from_base64(option.unwrap_or_default())
                    .map_err(telegram_to_anyhow)?;
                gateway
                    .get_poll_voters(chat_id, message_id, option)
                    .await
                    .map_err(telegram_to_anyhow)?
            };
            let entries: Vec<_> = voters
                .map(|voters| voters.voters.into_iter().collect())
                .unwrap_or_default();
            (
                userbot_core::export::contacts_from_profiles(&entries, self_id, now),
                "poll_voters",
            )
        }
        (Some(chat_id), None, _, _) => {
            let audience = gateway
                .get_chat_audience(ChatId(chat_id))
                .await
                .map_err(telegram_to_anyhow)?;
            let entries: Vec<_> = audience
                .members
                .into_iter()
                .map(|(user_id, member)| (user_id, member.profile))
                .collect();
            (
                userbot_core::export::contacts_from_profiles(&entries, self_id, now),
                "chat_audience",
            )
        }
        (None, None, _, _) => {
            let contacts = gateway.get_contacts().await.map_err(telegram_to_anyhow)?;
            (
                userbot_core::export::contacts_from_telegram(&contacts, self_id, now),
                "telegram_contacts",
            )
        }
        _ => bail!("--chat-id et --poll-message-id doivent être fournis ensemble"),
    };
    let enrichment = userbot_core::export::enrich_contacts(
        &mut selection.contacts,
        &gateway,
        &userbot_core::export::EnrichmentOptions {
            with_bio: request.with_bio,
            with_common_groups: request.with_groups,
            max_groups: request.max_groups,
        },
    )
    .await;
    let rendered = userbot_core::export::render_file(&selection.contacts);

    let mut purged = 0usize;
    let path = if request.dry_run {
        None
    } else if let Some(output) = request.output {
        if let Some(parent) = output
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("création du répertoire {}", parent.display()))?;
        }
        std::fs::write(&output, rendered.as_bytes())
            .with_context(|| format!("écriture vCard {}", output.display()))?;
        Some(output)
    } else {
        let files = userbot_core::export::ExportFiles::from_config(&config);
        let path = files
            .write("contacts", "vcf", rendered.as_bytes(), now)
            .await
            .map_err(core_to_anyhow)?;
        purged = files.purge_expired(now).await.map_err(core_to_anyhow)?;
        Some(path)
    };

    emit(json!({
        "written": path.is_some(),
        "file": path,
        "contacts": selection.contacts.len(),
        "skipped": selection.skipped,
        "source": source,
        "bytes": rendered.len(),
        "purged": purged,
        "enriched": {
            "bios": enrichment.bios,
            "group_lists": enrichment.group_lists,
            "failures": enrichment.failures,
        },
    }))
}

async fn cmd_link(cli: &Cli, chat_id: i64, message_id: i32) -> Result<()> {
    let ctx = SessionContext::load(cli).await?;
    let gateway = ctx.connect().await?;
    ensure_authorized(&gateway).await?;
    let link = gateway
        .build_message_link(ChatId(chat_id), MessageId(message_id))
        .await;
    emit(json!({"chat_id": chat_id, "message_id": message_id, "link": link}))
}

async fn cmd_poll_self_test(cli: &Cli, question: &str) -> Result<()> {
    use grammers_client::message::InputMessage;
    use grammers_client::tl;

    let ctx = SessionContext::load(cli).await?;
    let gateway = ctx.connect().await?;
    ensure_authorized(&gateway).await?;
    let self_id = gateway
        .self_id()
        .await
        .map_err(telegram_to_anyhow)?
        .ok_or_else(|| anyhow!("identifiant du compte indisponible"))?;

    let text = |value: &str| {
        tl::enums::TextWithEntities::Entities(tl::types::TextWithEntities {
            text: value.to_owned(),
            entities: Vec::new(),
        })
    };
    let answer = |value: &str, option: &str| {
        tl::enums::PollAnswer::Answer(tl::types::PollAnswer {
            text: text(value),
            option: option.as_bytes().to_vec(),
            media: None,
            added_by: None,
            date: None,
        })
    };
    let poll = tl::types::Poll {
        id: 0,
        closed: false,
        public_voters: true,
        multiple_choice: false,
        quiz: false,
        open_answers: false,
        revoting_disabled: false,
        shuffle_answers: false,
        hide_results_until_close: false,
        creator: false,
        subscribers_only: false,
        question: text(question),
        answers: vec![answer("Oui", "o"), answer("Non", "n")],
        close_period: None,
        close_date: None,
        countries_iso2: None,
        hash: 0,
    };
    let media = tl::enums::InputMedia::Poll(Box::new(tl::types::InputMediaPoll {
        poll: tl::enums::Poll::Poll(poll),
        correct_answers: None,
        attached_media: None,
        solution: None,
        solution_entities: None,
        solution_media: None,
    }));
    let chat_id = ChatId(self_id.0);
    let peer_id = userbot_core::telegram::grammers_gateway::peer_id_from_chat_id(chat_id)?;
    let peer_ref = peer_id.to_ambient_ref();

    let sent = gateway
        .raw_client()
        .send_message(peer_ref, InputMessage::new().media(media))
        .await
        .map_err(|error| anyhow!("envoi du sondage : {error}"))?;
    let message_id = MessageId(sent.id());

    let snapshot = gateway
        .get_poll_message(chat_id, message_id)
        .await
        .map_err(telegram_to_anyhow)?;
    let options: Vec<Value> = snapshot
        .as_ref()
        .map(|snapshot| {
            snapshot
                .options
                .iter()
                .map(|option| {
                    json!({
                        "option_base64": option.option.to_base64(),
                        "text": option.text,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let vote = tl::functions::messages::SendVote {
        peer: peer_ref.into(),
        msg_id: message_id.0,
        options: vec![b"o".to_vec()],
    };
    gateway
        .raw_client()
        .invoke(&vote)
        .await
        .map_err(|error| anyhow!("vote du sondage : {error}"))?;

    let voters = gateway
        .get_poll_voters(chat_id, message_id, OptionBytes(b"o".to_vec()))
        .await
        .map_err(telegram_to_anyhow)?;
    let voters = voters
        .map(|voters| {
            let ids: Vec<i64> = voters.voters.keys().map(|id| id.0).collect();
            json!({"count": voters.voters.len(), "pages": voters.pages, "user_ids": ids})
        })
        .unwrap_or(Value::Null);

    emit(json!({
        "message_id": message_id.0,
        "question": snapshot.as_ref().map(|snapshot| snapshot.question.clone()),
        "public_voters": snapshot.as_ref().map(|snapshot| snapshot.public_voters),
        "options": options,
        "voted_option": "o",
        "voters": voters,
    }))
}

async fn cmd_flood(cli: &Cli, chat_id: i64, calls: u32, interval_ms: u64) -> Result<()> {
    let ctx = SessionContext::load(cli).await?;
    let gateway = ctx.connect().await?;
    ensure_authorized(&gateway).await?;
    let started = Instant::now();
    for call in 1..=calls {
        match gateway.get_chat_audience(ChatId(chat_id)).await {
            Ok(audience) => {
                if call == calls {
                    emit(json!({
                        "kind": "no_flood",
                        "calls": calls,
                        "elapsed_ms": started.elapsed().as_millis(),
                        "last_count": audience.members.len(),
                    }))?;
                }
            }
            Err(TelegramError::FloodWait { seconds }) => {
                emit(json!({
                    "kind": "flood_wait",
                    "seconds": seconds,
                    "call": call,
                    "elapsed_ms": started.elapsed().as_millis(),
                }))?;
                return Ok(());
            }
            Err(error) => return Err(telegram_to_anyhow(error)),
        }
        if interval_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(interval_ms)).await;
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let log_level = std::env::var("LOG_LEVEL")
        .ok()
        .and_then(|value| LogLevel::parse(&value))
        .unwrap_or(LogLevel::Warn);
    let _ = userbot_core::logging::init_stderr(log_level, "poc-mtproto");
    let cli = Cli::parse();
    match &cli.command {
        Command::ImportSession { check } => cmd_import_session(&cli, *check).await,
        Command::Auth => cmd_auth(&cli).await,
        Command::Me => cmd_me(&cli).await,
        Command::Profile { user_id } => cmd_profile(&cli, *user_id).await,
        Command::Listen {
            include_incoming,
            self_ping,
            self_ping_count,
            self_ping_interval_ms,
            self_ping_chat,
            reply_commands,
        } => {
            cmd_listen(
                &cli,
                *include_incoming,
                self_ping.as_deref(),
                *self_ping_count,
                *self_ping_interval_ms,
                *self_ping_chat,
                *reply_commands,
            )
            .await
        }
        Command::PollInspect {
            chat_id,
            message_id,
        } => cmd_poll_inspect(&cli, *chat_id, *message_id).await,
        Command::PollVotes {
            chat_id,
            message_id,
            option_base64,
            all,
            show_profiles,
        } => {
            cmd_poll_votes(
                &cli,
                *chat_id,
                *message_id,
                option_base64.clone(),
                *all,
                *show_profiles,
            )
            .await
        }
        Command::Participants {
            chat_id,
            show_profiles,
        } => cmd_participants(&cli, *chat_id, *show_profiles).await,
        Command::Dm {
            chat_id,
            text,
            reply_to,
            no_link_preview,
            entities_file,
        } => {
            cmd_dm(
                &cli,
                *chat_id,
                text.clone(),
                *reply_to,
                *no_link_preview,
                entities_file.clone(),
            )
            .await
        }
        Command::Export {
            chat_id,
            reply_to,
            file,
        } => cmd_export(&cli, *chat_id, *reply_to, file.clone()).await,
        Command::ExportContacts {
            chat_id,
            poll_message_id,
            option_base64,
            all_options,
            without_bio,
            without_groups,
            max_groups,
            output,
            dry_run,
        } => {
            cmd_export_contacts(
                &cli,
                ExportContactsRequest {
                    chat_id: *chat_id,
                    poll_message_id: *poll_message_id,
                    option_base64: option_base64.clone(),
                    all_options: *all_options,
                    with_bio: !*without_bio,
                    with_groups: !*without_groups,
                    max_groups: *max_groups,
                    output: output.clone(),
                    dry_run: *dry_run,
                },
            )
            .await
        }
        Command::Link {
            chat_id,
            message_id,
        } => cmd_link(&cli, *chat_id, *message_id).await,
        Command::PollSelfTest { question } => cmd_poll_self_test(&cli, question).await,
        Command::Flood {
            chat_id,
            calls,
            interval_ms,
        } => cmd_flood(&cli, *chat_id, *calls, *interval_ms).await,
    }
}
