//! Synchro périodique des votants de sondage vers les abonnements des rappels.
//!
//! Parité legacy `PollSyncService` pour les déclencheurs `POLL_OPTION` : chaque votant de
//! l'option devient un abonné `ACTIVE` du rappel, un abonné qui n'a pas voté est retiré
//! (`UNSUBSCRIBED`), un votant revenu est réactivé. Les campagnes `.sondage` (`POLL`,
//! non-votants, compteurs de runs) viendront avec leur bloc.

use std::sync::Arc;

use sqlx::SqlitePool;

use crate::clock::Clock;
use crate::db::models::TriggerRow;
use crate::db::repos;
use crate::domain::status::{action_type, trigger_type};
use crate::domain::{ChatId, MessageId, OptionBytes};
use crate::error::CoreError;
use crate::services::audience::{PollAudienceService, SyncResult};
use crate::services::payload::WorkflowPayload;
use crate::telegram::TelegramGateway;

/// Compteurs cumulés d'un passage de synchro.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncTotals {
    pub added: u32,
    pub removed: u32,
    pub reactivated: u32,
    /// Déclencheurs dont la synchro a échoué (erreur journalisée, jamais fatale).
    pub failed: u32,
}

impl SyncTotals {
    pub fn merged(self, result: SyncResult) -> Self {
        Self {
            added: self.added + result.added,
            removed: self.removed + result.removed,
            reactivated: self.reactivated + result.reactivated,
            failed: self.failed,
        }
    }

    pub fn changed(&self) -> bool {
        self.added > 0 || self.removed > 0 || self.reactivated > 0
    }
}

pub struct PollSyncService {
    pool: SqlitePool,
    telegram: Arc<dyn TelegramGateway>,
    audience: Arc<PollAudienceService>,
    clock: Clock,
}

impl PollSyncService {
    pub fn new(pool: SqlitePool, telegram: Arc<dyn TelegramGateway>, clock: Clock) -> Self {
        let audience = Arc::new(PollAudienceService::new(
            pool.clone(),
            telegram.clone(),
            clock.clone(),
        ));
        Self {
            pool,
            telegram,
            audience,
            clock,
        }
    }

    pub fn clock(&self) -> &Clock {
        &self.clock
    }

    pub fn audience(&self) -> &Arc<PollAudienceService> {
        &self.audience
    }

    /// Synchronise tous les rappels d'option actifs (un échec n'arrête pas les autres).
    pub async fn sync_all(&self) -> Result<SyncTotals, CoreError> {
        let triggers =
            repos::list_active_triggers_with_workflow(&self.pool, trigger_type::POLL_OPTION)
                .await?;
        let mut totals = SyncTotals::default();
        for (trigger, _workflow) in triggers {
            match self.sync_trigger(&trigger).await {
                Ok(Some(result)) => totals = totals.merged(result),
                Ok(None) => {}
                Err(error) => {
                    totals.failed += 1;
                    tracing::warn!(
                        event = "poll.sync_failed",
                        extRef = %trigger.ext_ref,
                        err = %error,
                        "poll.sync_failed"
                    );
                }
            }
        }
        Ok(totals)
    }

    /// Synchronise les votants d'un déclencheur `POLL_OPTION`.
    ///
    /// Retourne `None` si la charge utile est incomplète ou si Telegram ne fournit pas les
    /// votants (sondage anonyme, erreur réseau) : rien n'est alors modifié.
    pub async fn sync_trigger(
        &self,
        trigger: &TriggerRow,
    ) -> Result<Option<SyncResult>, CoreError> {
        let steps = repos::list_steps_by_workflow(&self.pool, &trigger.workflow_id).await?;
        let Some(step) = steps
            .into_iter()
            .find(|step| step.action_type == action_type::SEND_MESSAGE)
        else {
            return Ok(None);
        };
        let payload = WorkflowPayload::parse(&step.config_payload)?;
        let Some(chat_id) = payload
            .chat_id
            .as_deref()
            .and_then(|value| value.parse::<i64>().ok())
        else {
            return Ok(None);
        };
        let Some(poll_message_id) = payload.poll_message_id else {
            return Ok(None);
        };
        let Some(option) = option_from_ext_ref(&trigger.ext_ref) else {
            return Ok(None);
        };

        let voters = match self
            .telegram
            .get_poll_voters(ChatId(chat_id), MessageId(poll_message_id), option)
            .await
        {
            Ok(Some(voters)) => voters,
            Ok(None) => {
                tracing::warn!(
                    event = "poll.sync_skipped",
                    extRef = %trigger.ext_ref,
                    reason = "voters_unavailable",
                    "poll.sync_skipped"
                );
                return Ok(None);
            }
            // Sondage supprimé, compte non admin, canal privé, chat non supergroupe…
            Err(error) if !error.is_transient() => {
                tracing::warn!(
                    event = "poll.sync_skipped",
                    extRef = %trigger.ext_ref,
                    reason = error.code(),
                    err = %error,
                    "poll.sync_skipped"
                );
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };

        let result = self
            .audience
            .sync_voters(&trigger.workflow_id, &voters.voters)
            .await?;
        if result.added > 0 || result.removed > 0 || result.reactivated > 0 {
            tracing::info!(
                event = "poll.sync",
                extRef = %trigger.ext_ref,
                added = result.added,
                removed = result.removed,
                reactivated = result.reactivated,
                "poll.sync"
            );
        }
        Ok(Some(result))
    }
}

/// Option d'un `ext_ref` `<pollId>:<base64(option)>`.
fn option_from_ext_ref(ext_ref: &str) -> Option<OptionBytes> {
    let (_, raw) = ext_ref.rsplit_once(':')?;
    OptionBytes::from_base64(raw)
        .ok()
        .filter(|option| !option.0.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::models::WorkflowStepRow;
    use crate::db::repos::{insert_trigger, insert_workflow, insert_workflow_step};
    use crate::domain::status::subscription;
    use crate::domain::{PollVoters, Profile, TelegramUserId};
    use crate::test_support::{FakeTelegramGateway, TestDb};

    const EXT_REF: &str = "777:MA==";
    const PAYLOAD: &str =
        r#"{"send":false,"text":"","replyToOption":true,"chatId":"-100123","pollMessageId":100}"#;

    async fn seed(db: &TestDb, payload: &str) {
        insert_workflow(&db.pool, "wf-1", "Rappel - Oui", true)
            .await
            .unwrap();
        insert_trigger(
            &db.pool,
            &TriggerRow {
                id: "trig-1".into(),
                workflow_id: "wf-1".into(),
                trigger_type: trigger_type::POLL_OPTION.into(),
                ext_ref: EXT_REF.into(),
                is_active: true,
                status: "EN_ATTENTE".into(),
            },
        )
        .await
        .unwrap();
        insert_workflow_step(
            &db.pool,
            &WorkflowStepRow {
                id: "step-1".into(),
                workflow_id: "wf-1".into(),
                step_order: 1,
                action_type: action_type::SEND_MESSAGE.into(),
                config_payload: payload.into(),
            },
        )
        .await
        .unwrap();
    }

    use crate::clock::Clock;
    use crate::domain::TelegramError;

    fn voters(entries: &[(i64, &str)]) -> PollVoters {
        PollVoters {
            voters: entries
                .iter()
                .map(|(id, username)| {
                    (
                        TelegramUserId(*id),
                        Profile {
                            display_name: None,
                            username: Some((*username).to_owned()),
                        },
                    )
                })
                .collect(),
            pages: 1,
        }
    }

    #[tokio::test]
    async fn sync_all_subscribes_voters_and_is_idempotent() {
        let db = TestDb::new().await;
        seed(&db, PAYLOAD).await;
        let gateway = Arc::new(
            FakeTelegramGateway::new()
                .with_self_id(TelegramUserId(999))
                .with_poll_voters(voters(&[(1, "a"), (2, "b"), (3, "c")])),
        );
        let sync = PollSyncService::new(
            db.pool.clone(),
            gateway,
            Clock::fixed(crate::time::TimestampMillis(1_792_710_317_916)),
        );

        let totals = sync.sync_all().await.unwrap();
        assert_eq!(totals.added, 3);
        assert_eq!(totals.removed, 0);
        assert_eq!(totals.failed, 0);
        assert!(totals.changed());

        let subscriptions = repos::list_subscriptions_by_workflow(&db.pool, "wf-1")
            .await
            .unwrap();
        assert_eq!(subscriptions.len(), 3);
        assert!(
            subscriptions
                .iter()
                .all(|subscription| subscription.status == subscription::ACTIVE)
        );
        let carol = repos::get_user(&db.pool, 2).await.unwrap().unwrap();
        assert_eq!(carol.username.as_deref(), Some("b"));

        let again = sync.sync_all().await.unwrap();
        assert_eq!(again, SyncTotals::default());
        assert!(!again.changed());
        db.cleanup().await;
    }

    #[tokio::test]
    async fn skips_trigger_when_voters_are_unavailable() {
        let db = TestDb::new().await;
        seed(&db, PAYLOAD).await;
        let gateway = Arc::new(FakeTelegramGateway::new().with_self_id(TelegramUserId(999)));
        let sync = PollSyncService::new(
            db.pool.clone(),
            gateway,
            Clock::fixed(crate::time::TimestampMillis(1_792_710_317_916)),
        );

        let totals = sync.sync_all().await.unwrap();
        assert_eq!(totals, SyncTotals::default());
        assert!(
            repos::list_subscriptions_by_workflow(&db.pool, "wf-1")
                .await
                .unwrap()
                .is_empty()
        );
        db.cleanup().await;
    }

    #[tokio::test]
    async fn skips_trigger_with_incomplete_payload() {
        let db = TestDb::new().await;
        seed(&db, r#"{"send":false,"text":"","replyToOption":true}"#).await;
        let gateway = Arc::new(
            FakeTelegramGateway::new()
                .with_self_id(TelegramUserId(999))
                .with_poll_voters(voters(&[(1, "a")])),
        );
        let sync = PollSyncService::new(
            db.pool.clone(),
            gateway,
            Clock::fixed(crate::time::TimestampMillis(1_792_710_317_916)),
        );
        let totals = sync.sync_all().await.unwrap();
        assert_eq!(totals, SyncTotals::default());
        assert!(
            repos::list_subscriptions_by_workflow(&db.pool, "wf-1")
                .await
                .unwrap()
                .is_empty()
        );
        db.cleanup().await;
    }

    #[test]
    fn parses_option_bytes_from_ext_ref() {
        let option = option_from_ext_ref("6030779333700748536:NA==").unwrap();
        assert_eq!(option.0, b"4".to_vec());
        assert!(option_from_ext_ref("777:").is_none());
        assert!(option_from_ext_ref("777:!!").is_none());
        assert!(option_from_ext_ref("777").is_none());
    }
    #[tokio::test]
    async fn skips_permanently_on_account_limits() {
        for error in [
            TelegramError::AdminRequired,
            TelegramError::ChannelPrivate,
            TelegramError::UnsupportedChat,
            TelegramError::MessageNotFound,
        ] {
            let db = TestDb::new().await;
            seed(&db, PAYLOAD).await;
            let gateway = Arc::new(
                FakeTelegramGateway::new()
                    .with_self_id(TelegramUserId(999))
                    .with_poll_voters_error(error.clone()),
            );
            let sync = PollSyncService::new(
                db.pool.clone(),
                gateway,
                Clock::fixed(crate::time::TimestampMillis(1_792_710_317_916)),
            );
            let totals = sync.sync_all().await.unwrap();
            assert_eq!(totals, SyncTotals::default(), "{error:?}");
            assert!(
                repos::list_subscriptions_by_workflow(&db.pool, "wf-1")
                    .await
                    .unwrap()
                    .is_empty(),
                "{error:?}"
            );
            db.cleanup().await;
        }
    }

    #[tokio::test]
    async fn counts_transient_error_as_failure() {
        let db = TestDb::new().await;
        seed(&db, PAYLOAD).await;
        let gateway = Arc::new(
            FakeTelegramGateway::new()
                .with_self_id(TelegramUserId(999))
                .with_poll_voters_error(TelegramError::Unavailable("réseau".into())),
        );
        let sync = PollSyncService::new(
            db.pool.clone(),
            gateway,
            Clock::fixed(crate::time::TimestampMillis(1_792_710_317_916)),
        );
        let totals = sync.sync_all().await.unwrap();
        assert_eq!(totals.failed, 1);
        assert_eq!(totals.added, 0);
        db.cleanup().await;
    }
}
