#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Suite live opt-in : session Telegram réelle (API_ID, API_HASH, SESSION_STRING).
//!
//! Jamais exécutée en CI. Lancement :
//! `cargo test -p userbot-core --features test-support --test live -- --ignored --nocapture`
//! Sans les variables d'environnement requises, chaque test se termine en `skipped`.

use std::path::PathBuf;
use std::sync::Arc;

use grammers_client::message::InputMessage;
use grammers_client::tl;
use userbot_core::clock::Clock;
use userbot_core::db::models::{
    DeliveryRow, ExecutionTaskRow, SubscriptionRow, TriggerRow, WorkflowStepRow,
};
use userbot_core::db::repos;
use userbot_core::domain::status::{delivery, subscription, task};
use userbot_core::domain::{ChatId, MessageId, OptionBytes, TelegramError};
use userbot_core::services::{ExecutionScheduler, ExecutionService};
use userbot_core::telegram::{
    FileSessionStore, GrammersGateway, PersistentSession, SessionBlob, SessionStore,
    TelegramGateway, import_teleproto_session_string,
};
use userbot_core::test_support::TestDb;
use userbot_core::time::TimestampMillis;

struct LiveEnv {
    gateway: Arc<GrammersGateway>,
    self_id: i64,
    session_path: PathBuf,
}

impl LiveEnv {
    /// `None` si la configuration live est absente (test `skipped`).
    async fn load() -> Option<Self> {
        let api_id = std::env::var("API_ID").ok()?.trim().parse::<i32>().ok()?;
        let _api_hash = std::env::var("API_HASH").ok()?;
        let session_string = std::env::var("SESSION_STRING").ok()?;

        let session_path = std::env::temp_dir().join(format!(
            "userbot-live-{}.session.json",
            uuid::Uuid::new_v4()
        ));
        let data = import_teleproto_session_string(&session_string).ok()?;
        let blob = SessionBlob::from_session_data(&data).ok()?;
        let store: Arc<dyn SessionStore> = Arc::new(FileSessionStore::new(&session_path));
        store.save(&blob).await.ok()?;
        let session = Arc::new(PersistentSession::load(store).await.ok()?);
        let gateway = Arc::new(GrammersGateway::connect(api_id, session).await.ok()?);
        if !gateway.is_authorized().await.ok()? {
            return None;
        }
        let self_id = gateway.self_id().await.ok()??.0;
        Some(Self {
            gateway,
            self_id,
            session_path,
        })
    }

    fn chat_id(&self) -> ChatId {
        ChatId(self.self_id)
    }

    async fn cleanup(self) {
        let _ = self.gateway.disconnect().await;
        let _ = std::fs::remove_file(&self.session_path);
        let mut lock = self.session_path.clone().into_os_string();
        lock.push(".lock");
        let _ = std::fs::remove_file(PathBuf::from(lock));
    }
}

fn text_value(value: &str) -> tl::enums::TextWithEntities {
    tl::enums::TextWithEntities::Entities(tl::types::TextWithEntities {
        text: value.to_owned(),
        entities: Vec::new(),
    })
}

/// Publie un sondage (Oui/Non) dans les messages enregistrés et vote pour « o ».
async fn publish_and_vote(env: &LiveEnv, public_voters: bool) -> (MessageId, OptionBytes) {
    let answer = |value: &str, option: &str| {
        tl::enums::PollAnswer::Answer(tl::types::PollAnswer {
            text: text_value(value),
            option: option.as_bytes().to_vec(),
            media: None,
            added_by: None,
            date: None,
        })
    };
    let poll = tl::types::Poll {
        id: 0,
        closed: false,
        public_voters,
        multiple_choice: false,
        quiz: false,
        open_answers: false,
        revoting_disabled: false,
        shuffle_answers: false,
        hide_results_until_close: false,
        creator: false,
        subscribers_only: false,
        question: text_value("Question live userbot"),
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
    let peer_id = userbot_core::telegram::grammers_gateway::peer_id_from_chat_id(env.chat_id())
        .expect("peer id du chat personnel");
    let peer_ref = peer_id.to_ambient_ref();
    let sent = env
        .gateway
        .raw_client()
        .send_message(peer_ref, InputMessage::new().media(media))
        .await
        .expect("envoi du sondage");
    let message_id = MessageId(sent.id());
    env.gateway
        .raw_client()
        .invoke(&tl::functions::messages::SendVote {
            peer: peer_ref.into(),
            msg_id: message_id.0,
            options: vec![b"o".to_vec()],
        })
        .await
        .expect("vote du sondage");
    (message_id, OptionBytes(b"o".to_vec()))
}

async fn delete_message(env: &LiveEnv, message_id: MessageId) {
    let _ = env
        .gateway
        .raw_client()
        .invoke(&tl::functions::messages::DeleteMessages {
            id: vec![message_id.0],
            revoke: true,
        })
        .await;
}

#[tokio::test]
#[ignore = "live: nécessite API_ID, API_HASH, SESSION_STRING"]
async fn live_self_poll_exposes_voters() {
    let Some(env) = LiveEnv::load().await else {
        eprintln!("skipped: configuration live absente");
        return;
    };
    let (message_id, option) = publish_and_vote(&env, true).await;

    let snapshot = env
        .gateway
        .get_poll_message(env.chat_id(), message_id)
        .await
        .expect("sondage lisible")
        .expect("sondage présent");
    assert!(snapshot.public_voters);
    assert!(snapshot.options.iter().any(|entry| entry.option == option));

    let voters = env
        .gateway
        .get_poll_voters(env.chat_id(), message_id, option)
        .await
        .expect("votants lisibles")
        .expect("sondage public : votants disponibles");
    assert_eq!(voters.voters.len(), 1);
    assert!(
        voters
            .voters
            .contains_key(&userbot_core::domain::TelegramUserId(env.self_id))
    );
    assert!(voters.pages >= 1);

    delete_message(&env, message_id).await;
    env.cleanup().await;
}

#[tokio::test]
#[ignore = "live: nécessite API_ID, API_HASH, SESSION_STRING"]
async fn live_anonymous_poll_hides_voters() {
    let Some(env) = LiveEnv::load().await else {
        eprintln!("skipped: configuration live absente");
        return;
    };
    let (message_id, option) = publish_and_vote(&env, false).await;

    let snapshot = env
        .gateway
        .get_poll_message(env.chat_id(), message_id)
        .await
        .expect("sondage lisible")
        .expect("sondage présent");
    assert!(!snapshot.public_voters);

    // Sondage anonyme : Telegram ne donne pas les votants → None, aucune erreur.
    let voters = env
        .gateway
        .get_poll_voters(env.chat_id(), message_id, option)
        .await
        .expect("pas d'erreur sur sondage anonyme");
    assert!(voters.is_none());

    delete_message(&env, message_id).await;
    env.cleanup().await;
}

#[tokio::test]
#[ignore = "live: nécessite API_ID, API_HASH, SESSION_STRING"]
async fn live_unretrievable_ids_report_clean_errors() {
    let Some(env) = LiveEnv::load().await else {
        eprintln!("skipped: configuration live absente");
        return;
    };

    // Message inexistant : `None` ou erreur permanente explicite, jamais transitoire.
    match env
        .gateway
        .get_poll_message(env.chat_id(), MessageId(2_000_000_000))
        .await
    {
        Ok(None) => {}
        Err(error) if !error.is_transient() => {
            eprintln!("message inexistant → {} ({error})", error.code());
        }
        other => panic!("inattendu pour un message inexistant : {other:?}"),
    }

    // Le chat personnel n'est pas un supergroupe/canal : pas de liste de membres.
    match env.gateway.get_chat_audience(env.chat_id()).await {
        Err(TelegramError::UnsupportedChat) => {}
        Err(error) if !error.is_transient() => {
            eprintln!("audience du chat personnel → {} ({error})", error.code());
        }
        other => panic!("inattendu pour l'audience du chat personnel : {other:?}"),
    }

    // Sonde optionnelle : canal où le compte n'est pas administrateur.
    if let Ok(raw) = std::env::var("LIVE_NON_ADMIN_CHAT_ID")
        && let Ok(chat_id) = raw.trim().parse::<i64>()
    {
        match env.gateway.get_chat_audience(ChatId(chat_id)).await {
            Err(TelegramError::AdminRequired) => {}
            Err(error) if !error.is_transient() => {
                eprintln!("canal non admin → {} ({error})", error.code());
            }
            other => panic!("inattendu pour un canal non admin : {other:?}"),
        }
    } else {
        eprintln!("skipped: LIVE_NON_ADMIN_CHAT_ID non défini");
    }

    env.cleanup().await;
}

#[tokio::test]
#[ignore = "live: nécessite API_ID, API_HASH, SESSION_STRING"]
async fn live_execution_scheduler_delivers_due_and_stale_tasks() {
    let Some(env) = LiveEnv::load().await else {
        eprintln!("skipped: configuration live absente");
        return;
    };
    let db = TestDb::new().await;
    let now = TimestampMillis::now();
    let stale = TimestampMillis(now.0 - 6 * 60 * 1000);
    let chat_id = env.self_id.to_string();
    // Jeton unique pour retrouver et supprimer les messages de test à la fin.
    let token = format!("Test live userbot {}", uuid::Uuid::new_v4());

    repos::insert_workflow(&db.pool, "wf-live", "Rappel live", true)
        .await
        .unwrap();
    repos::insert_trigger(
        &db.pool,
        &TriggerRow {
            id: "trig-live".into(),
            workflow_id: "wf-live".into(),
            trigger_type: "POLL_OPTION".into(),
            ext_ref: "1:MA==".into(),
            is_active: true,
            status: "EN_COURS".into(),
        },
    )
    .await
    .unwrap();
    repos::insert_workflow_step(
        &db.pool,
        &WorkflowStepRow {
            id: "step-live".into(),
            workflow_id: "wf-live".into(),
            step_order: 1,
            action_type: "SEND_MESSAGE".into(),
            config_payload: format!(
                r#"{{"send":true,"text":"{token}","replyToOption":true,"chatId":"{chat_id}"}}"#
            ),
        },
    )
    .await
    .unwrap();
    repos::insert_user(&db.pool, env.self_id, now)
        .await
        .unwrap();
    repos::insert_subscription(
        &db.pool,
        &SubscriptionRow {
            id: "sub-live".into(),
            user_id: env.self_id,
            workflow_id: "wf-live".into(),
            status: subscription::ACTIVE.into(),
            created_at: now,
        },
    )
    .await
    .unwrap();

    // Tâche 1 : planifiée, échéance déjà atteinte.
    repos::insert_delivery(
        &db.pool,
        &DeliveryRow {
            id: "del-due".into(),
            user_id: env.self_id,
            trigger_id: "trig-live".into(),
            subscription_id: "sub-live".into(),
            step_id: "step-live".into(),
            mode: "SCHEDULED".into(),
            status: delivery::SCHEDULED.into(),
            chat_id: Some(chat_id.clone()),
            run_id: None,
            external_message_id: None,
            scheduled_for: Some(now),
            sent_at: None,
            attempts: 0,
            last_error: None,
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    repos::insert_execution_task(
        &db.pool,
        &ExecutionTaskRow {
            id: "task-due".into(),
            subscription_id: "sub-live".into(),
            step_id: "step-live".into(),
            run_at: now,
            status: task::PENDING.into(),
            attempts: 0,
            external_id: None,
            delivery_id: Some("del-due".into()),
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .unwrap();

    // Tâche 2 : restée PROCESSING après un crash, périmée depuis 6 minutes.
    repos::insert_delivery(
        &db.pool,
        &DeliveryRow {
            id: "del-stale".into(),
            user_id: env.self_id,
            trigger_id: "trig-live".into(),
            subscription_id: "sub-live".into(),
            step_id: "step-live".into(),
            mode: "IMMEDIATE".into(),
            status: delivery::SENDING.into(),
            chat_id: Some(chat_id),
            run_id: None,
            external_message_id: None,
            scheduled_for: Some(stale),
            sent_at: None,
            attempts: 1,
            last_error: None,
            created_at: stale,
            updated_at: stale,
        },
    )
    .await
    .unwrap();
    repos::insert_execution_task(
        &db.pool,
        &ExecutionTaskRow {
            id: "task-stale".into(),
            subscription_id: "sub-live".into(),
            step_id: "step-live".into(),
            run_at: stale,
            status: task::PROCESSING.into(),
            attempts: 1,
            external_id: None,
            delivery_id: Some("del-stale".into()),
            created_at: stale,
            updated_at: stale,
        },
    )
    .await
    .unwrap();

    let gateway: Arc<dyn TelegramGateway> = env.gateway.clone();
    let execution = Arc::new(ExecutionService::new(
        db.pool.clone(),
        gateway,
        Clock::system(),
    ));
    let scheduler = ExecutionScheduler::new(execution);
    let tick = scheduler.tick().await.unwrap();
    assert_eq!(tick.processed, 2, "les deux tâches doivent être livrées");
    assert_eq!(tick.failed, 0);

    for id in ["del-due", "del-stale"] {
        let delivery = repos::get_delivery(&db.pool, id).await.unwrap().unwrap();
        assert_eq!(delivery.status, delivery::DONE, "{id}");
        assert!(delivery.sent_at.is_some(), "{id}");
    }
    for id in ["task-due", "task-stale"] {
        let task = repos::get_execution_task(&db.pool, id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(task.status, task::COMPLETED, "{id}");
    }

    // Nettoyage : supprime les messages de test dans les messages enregistrés.
    let mut deleted = 0usize;
    let peer_id = userbot_core::telegram::grammers_gateway::peer_id_from_chat_id(env.chat_id())
        .expect("peer id du chat personnel");
    let peer_ref = peer_id.to_ambient_ref();
    let mut iter = env.gateway.raw_client().iter_messages(peer_ref).limit(20);
    while let Ok(Some(message)) = iter.next().await {
        if message.text().contains(&token) {
            let id = message.id();
            let _ = env
                .gateway
                .raw_client()
                .delete_messages(peer_ref, &[id])
                .await;
            deleted += 1;
        }
    }
    assert_eq!(deleted, 2, "messages de test supprimés");

    db.cleanup().await;
    env.cleanup().await;
}
