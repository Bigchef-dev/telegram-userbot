//! Gestion de l'audience : abonnements et annulation des envois actifs.
//!
//! Ce service est le seul à modifier `subscriptions` et à annuler les `deliveries`
//! d'une audience (cf. plan, `PollAudienceService`).

use std::collections::HashMap;
use std::sync::Arc;

use sqlx::SqlitePool;

use crate::clock::Clock;
use crate::db::models::SubscriptionRow;
use crate::db::repos;
use crate::domain::status::{delivery, subscription};
use crate::domain::{Profile, TelegramUserId};
use crate::error::CoreError;
use crate::telegram::TelegramGateway;

/// Destinataire d'un envoi : l'abonnement et l'utilisateur Telegram visé.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recipient {
    pub subscription_id: String,
    pub user_id: TelegramUserId,
}

/// Champs facultatifs mis à jour lors d'un rattachement d'utilisateur.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnsureSubscriberOptions {
    /// Nouveau pointeur `current_reminder_ref` (les autres champs restent inchangés).
    pub current_reminder_ref: Option<String>,
    pub display_name: Option<String>,
    pub username: Option<String>,
}

/// Résultat d'un rattachement : abonnement créé ou réactivé.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubscriberOutcome {
    pub created: bool,
    pub reactivated: bool,
}

/// Compteurs d'une synchro de votants (parité legacy `syncVoters`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncResult {
    pub added: u32,
    pub removed: u32,
    pub reactivated: u32,
}

fn non_empty(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

#[derive(Clone)]
pub struct PollAudienceService {
    pool: SqlitePool,
    telegram: Arc<dyn TelegramGateway>,
    clock: Clock,
}

impl PollAudienceService {
    pub fn new(pool: SqlitePool, telegram: Arc<dyn TelegramGateway>, clock: Clock) -> Self {
        Self {
            pool,
            telegram,
            clock,
        }
    }

    pub fn clock(&self) -> &Clock {
        &self.clock
    }

    /// Point d'entrée unique pour rattacher un utilisateur à un rappel : crée l'utilisateur
    /// et l'abonnement si nécessaire, réactive un abonnement désinscrit.
    pub async fn ensure_subscriber(
        &self,
        user_id: TelegramUserId,
        workflow_id: &str,
        options: EnsureSubscriberOptions,
    ) -> Result<SubscriberOutcome, CoreError> {
        let now = self.clock.now();
        repos::upsert_user(
            &self.pool,
            user_id.0,
            options.username.as_deref(),
            options.display_name.as_deref(),
            options.current_reminder_ref.as_deref(),
            now,
        )
        .await?;

        let Some(existing) = repos::find_subscription(&self.pool, user_id.0, workflow_id).await?
        else {
            repos::insert_subscription(
                &self.pool,
                &crate::db::models::SubscriptionRow {
                    id: uuid::Uuid::new_v4().to_string(),
                    user_id: user_id.0,
                    workflow_id: workflow_id.to_owned(),
                    status: subscription::ACTIVE.to_owned(),
                    created_at: now,
                },
            )
            .await?;
            return Ok(SubscriberOutcome {
                created: true,
                reactivated: false,
            });
        };

        if existing.status == subscription::UNSUBSCRIBED {
            repos::update_subscription_status(&self.pool, &existing.id, subscription::ACTIVE)
                .await?;
            return Ok(SubscriberOutcome {
                created: false,
                reactivated: true,
            });
        }

        Ok(SubscriberOutcome::default())
    }

    /// Réconcilie les votants d'une option avec les abonnements du rappel.
    ///
    /// - votant sans abonnement → abonnement `ACTIVE` créé ;
    /// - abonnement `UNSUBSCRIBED` → réactivé ;
    /// - sinon le profil est mis à jour (les champs absents sont conservés) ;
    /// - abonnement `ACTIVE` d'un non-votant → `unsubscribe` ;
    /// - `OPT_OUT` (`.uncible`) et `RESPONDED` ne sont jamais modifiés ;
    /// - le compte de la session (opérateur) est ignoré.
    pub async fn sync_voters(
        &self,
        workflow_id: &str,
        voters: &HashMap<TelegramUserId, Profile>,
    ) -> Result<SyncResult, CoreError> {
        let self_id = self.telegram.self_id().await?;
        let subscriptions = repos::list_subscriptions_by_workflow(&self.pool, workflow_id).await?;
        let mut result = SyncResult::default();

        for (user_id, profile) in voters {
            if self_id == Some(*user_id) {
                continue;
            }
            let display_name = non_empty(&profile.display_name);
            let username = non_empty(&profile.username);
            let existing = subscriptions
                .iter()
                .find(|subscription| subscription.user_id == user_id.0);
            match existing {
                None => {
                    let outcome = self
                        .ensure_subscriber(
                            *user_id,
                            workflow_id,
                            EnsureSubscriberOptions {
                                display_name,
                                username,
                                ..EnsureSubscriberOptions::default()
                            },
                        )
                        .await?;
                    if outcome.created {
                        result.added += 1;
                    }
                }
                Some(subscription) if subscription.status == subscription::UNSUBSCRIBED => {
                    let outcome = self
                        .ensure_subscriber(
                            *user_id,
                            workflow_id,
                            EnsureSubscriberOptions {
                                display_name,
                                username,
                                ..EnsureSubscriberOptions::default()
                            },
                        )
                        .await?;
                    if outcome.reactivated {
                        result.reactivated += 1;
                    }
                }
                Some(_) => {
                    if display_name.is_some() || username.is_some() {
                        repos::upsert_user(
                            &self.pool,
                            user_id.0,
                            username.as_deref(),
                            display_name.as_deref(),
                            None,
                            self.clock.now(),
                        )
                        .await?;
                    }
                }
            }
        }

        for subscription in &subscriptions {
            if self_id.map(|id| id.0) == Some(subscription.user_id) {
                continue;
            }
            if voters.contains_key(&TelegramUserId(subscription.user_id)) {
                continue;
            }
            if subscription.status != subscription::ACTIVE {
                continue;
            }
            self.unsubscribe(subscription).await?;
            result.removed += 1;
        }

        Ok(result)
    }

    /// Retire un abonné d'un rappel : annule ses envois actifs en `UNSUBSCRIBED`, marque
    /// `DONE_UNSUBSCRIBED` si son dernier envoi était `DONE`, puis passe son abonnement en
    /// `UNSUBSCRIBED`.
    pub async fn unsubscribe(&self, subscription: &SubscriptionRow) -> Result<(), CoreError> {
        let cancelled = self
            .cancel_active(&subscription.id, delivery::UNSUBSCRIBED)
            .await?;
        if cancelled == 0
            && let Some(latest) =
                repos::latest_delivery_for_subscription(&self.pool, &subscription.id).await?
            && latest.status == delivery::DONE
        {
            repos::update_delivery_status(
                &self.pool,
                &latest.id,
                delivery::DONE_UNSUBSCRIBED,
                latest.attempts,
                latest.last_error.as_deref(),
                self.clock.now(),
            )
            .await?;
        }
        repos::update_subscription_status(&self.pool, &subscription.id, subscription::UNSUBSCRIBED)
            .await
    }

    /// Destinataires actifs d'un rappel, hors compte de la session Telegram (l'opérateur).
    pub async fn active_recipients(&self, workflow_id: &str) -> Result<Vec<Recipient>, CoreError> {
        let self_id = self.telegram.self_id().await?;
        let subscriptions = repos::list_subscriptions_by_workflow(&self.pool, workflow_id).await?;
        let mut recipients: Vec<Recipient> = subscriptions
            .into_iter()
            .filter(|subscription| subscription.status == subscription::ACTIVE)
            .filter(|subscription| self_id.map(|id| id.0) != Some(subscription.user_id))
            .map(|subscription| Recipient {
                subscription_id: subscription.id,
                user_id: TelegramUserId(subscription.user_id),
            })
            .collect();
        recipients.sort_by_key(|recipient| recipient.user_id.0);
        Ok(recipients)
    }

    /// Abonnements d'un rappel dans les statuts fournis, triés par date de création.
    pub async fn subscriptions_in_statuses(
        &self,
        workflow_id: &str,
        statuses: &[&str],
    ) -> Result<Vec<crate::db::models::SubscriptionRow>, CoreError> {
        let subscriptions = repos::list_subscriptions_by_workflow(&self.pool, workflow_id).await?;
        Ok(subscriptions
            .into_iter()
            .filter(|subscription| statuses.contains(&subscription.status.as_str()))
            .collect())
    }

    /// Désinscrit un utilisateur d'un rappel (`.uncible`) : annule ses envois actifs puis
    /// passe son abonnement en `OPT_OUT`. Retourne `false` s'il n'était pas abonné.
    pub async fn mark_opt_out(
        &self,
        user_id: TelegramUserId,
        workflow_id: &str,
    ) -> Result<bool, CoreError> {
        let Some(subscription) =
            repos::find_subscription(&self.pool, user_id.0, workflow_id).await?
        else {
            return Ok(false);
        };
        self.cancel_active(&subscription.id, delivery::CANCELLED)
            .await?;
        repos::update_subscription_status(&self.pool, &subscription.id, subscription::OPT_OUT)
            .await?;
        Ok(true)
    }

    /// Annule tous les envois actifs d'un abonnement avec le statut fourni.
    ///
    /// Retourne le nombre d'envois annulés.
    pub async fn cancel_active(
        &self,
        subscription_id: &str,
        delivery_status: &str,
    ) -> Result<u64, CoreError> {
        let active =
            repos::list_active_deliveries_for_subscription(&self.pool, subscription_id).await?;
        if active.is_empty() {
            return Ok(0);
        }
        let ids: Vec<String> = active.into_iter().map(|delivery| delivery.id).collect();
        repos::cancel_deliveries_and_tasks(&self.pool, &ids, delivery_status, self.clock.now())
            .await
    }

    /// Annule les envois actifs de tous les abonnés d'un rappel.
    ///
    /// Retourne le nombre d'envois annulés.
    pub async fn cancel_workflow_active(
        &self,
        workflow_id: &str,
        delivery_status: &str,
    ) -> Result<u64, CoreError> {
        let subscriptions = repos::list_subscriptions_by_workflow(&self.pool, workflow_id).await?;
        let mut cancelled = 0;
        for subscription in subscriptions {
            cancelled += self
                .cancel_active(&subscription.id, delivery_status)
                .await?;
        }
        Ok(cancelled)
    }

    /// Supprime définitivement un rappel : efface les pointeurs `current_reminder_ref` et
    /// `current_poll_ref` égaux à `ext_ref`, puis supprime abonnements, envois, tâches et
    /// workflow (`.rappel delete`).
    pub async fn delete_workflow_data(
        &self,
        workflow_id: &str,
        ext_ref: &str,
    ) -> Result<(), CoreError> {
        let now = self.clock.now();
        repos::clear_pointers_for_ref(&self.pool, ext_ref, now).await?;
        repos::delete_workflow_data(&self.pool, workflow_id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::models::{DeliveryRow, TriggerRow, WorkflowStepRow};
    use crate::db::repos::{
        insert_delivery, insert_subscription, insert_trigger, insert_user, insert_workflow,
        insert_workflow_step,
    };
    use crate::domain::status::{delivery, trigger_type};
    use crate::test_support::{FakeTelegramGateway, TestDb};
    use crate::time::TimestampMillis;

    async fn seed_workflow(db: &TestDb) {
        insert_workflow(&db.pool, "wf-1", "Rappel - Oui", true)
            .await
            .unwrap();
        insert_trigger(
            &db.pool,
            &TriggerRow {
                id: "trig-1".into(),
                workflow_id: "wf-1".into(),
                trigger_type: trigger_type::POLL_OPTION.into(),
                ext_ref: "777:MA==".into(),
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
                action_type: "SEND_MESSAGE".into(),
                config_payload: "{}".into(),
            },
        )
        .await
        .unwrap();
    }

    async fn add_subscription(db: &TestDb, user_id: i64, status: &str) -> String {
        let now = TimestampMillis::now();
        if repos::get_user(&db.pool, user_id).await.unwrap().is_none() {
            insert_user(&db.pool, user_id, now).await.unwrap();
        }
        let id = format!("sub-{user_id}");
        insert_subscription(
            &db.pool,
            &SubscriptionRow {
                id: id.clone(),
                user_id,
                workflow_id: "wf-1".into(),
                status: status.into(),
                created_at: now,
            },
        )
        .await
        .unwrap();
        id
    }

    async fn add_delivery(
        db: &TestDb,
        id: &str,
        user_id: i64,
        subscription_id: &str,
        status: &str,
    ) {
        let now = TimestampMillis::now();
        insert_delivery(
            &db.pool,
            &DeliveryRow {
                id: id.into(),
                user_id,
                trigger_id: "trig-1".into(),
                subscription_id: subscription_id.into(),
                step_id: "step-1".into(),
                mode: "IMMEDIATE".into(),
                status: status.into(),
                chat_id: Some(user_id.to_string()),
                run_id: None,
                external_message_id: None,
                scheduled_for: Some(now),
                sent_at: (status == delivery::DONE).then_some(now),
                attempts: 1,
                last_error: None,
                created_at: now,
                updated_at: now,
            },
        )
        .await
        .unwrap();
    }

    fn profile(username: Option<&str>, display_name: Option<&str>) -> Profile {
        Profile {
            display_name: display_name.map(ToOwned::to_owned),
            username: username.map(ToOwned::to_owned),
        }
    }

    fn service(db: &TestDb, gateway: Arc<dyn TelegramGateway>) -> PollAudienceService {
        PollAudienceService::new(
            db.pool.clone(),
            gateway,
            Clock::fixed(TimestampMillis(1_792_710_317_916)),
        )
    }

    async fn subscription_status(db: &TestDb, id: &str) -> Option<String> {
        repos::get_subscription(&db.pool, id)
            .await
            .unwrap()
            .map(|subscription| subscription.status)
    }

    #[tokio::test]
    async fn sync_voters_adds_reactivates_and_removes_subscribers() {
        let db = TestDb::new().await;
        seed_workflow(&db).await;
        add_subscription(&db, 10, subscription::ACTIVE).await;
        add_subscription(&db, 11, subscription::UNSUBSCRIBED).await;
        add_subscription(&db, 12, subscription::ACTIVE).await;
        add_subscription(&db, 13, subscription::OPT_OUT).await;
        add_subscription(&db, 14, subscription::RESPONDED).await;

        let gateway = Arc::new(FakeTelegramGateway::new().with_self_id(TelegramUserId(999)));
        let audience = service(&db, gateway);

        let mut voters = HashMap::new();
        voters.insert(TelegramUserId(10), profile(Some("alice"), Some("Alice")));
        voters.insert(TelegramUserId(11), profile(None, Some("Bob")));
        voters.insert(TelegramUserId(20), profile(Some("carol"), None));
        // L'opérateur n'est jamais abonné, même s'il apparaît dans les votants.
        voters.insert(TelegramUserId(999), profile(Some("self"), None));

        let result = audience.sync_voters("wf-1", &voters).await.unwrap();
        assert_eq!(
            result,
            SyncResult {
                added: 1,
                removed: 1,
                reactivated: 1,
            }
        );

        assert_eq!(
            subscription_status(&db, "sub-10").await.as_deref(),
            Some(subscription::ACTIVE)
        );
        assert_eq!(
            subscription_status(&db, "sub-11").await.as_deref(),
            Some(subscription::ACTIVE)
        );
        assert_eq!(
            subscription_status(&db, "sub-12").await.as_deref(),
            Some(subscription::UNSUBSCRIBED)
        );
        assert_eq!(
            subscription_status(&db, "sub-13").await.as_deref(),
            Some(subscription::OPT_OUT)
        );
        assert_eq!(
            subscription_status(&db, "sub-14").await.as_deref(),
            Some(subscription::RESPONDED)
        );
        // Les abonnements créés reçoivent un identifiant généré : on les retrouve par
        // utilisateur.
        let carol = repos::find_subscription(&db.pool, 20, "wf-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(carol.status, subscription::ACTIVE);
        assert!(
            repos::find_subscription(&db.pool, 999, "wf-1")
                .await
                .unwrap()
                .is_none()
        );

        let alice = repos::get_user(&db.pool, 10).await.unwrap().unwrap();
        assert_eq!(alice.username.as_deref(), Some("alice"));
        assert_eq!(alice.display_name.as_deref(), Some("Alice"));
        let bob = repos::get_user(&db.pool, 11).await.unwrap().unwrap();
        assert_eq!(bob.display_name.as_deref(), Some("Bob"));

        // Deuxième passage : idempotent.
        let again = audience.sync_voters("wf-1", &voters).await.unwrap();
        assert_eq!(again, SyncResult::default());
        db.cleanup().await;
    }

    #[tokio::test]
    async fn unsubscribe_marks_done_delivery_as_done_unsubscribed() {
        let db = TestDb::new().await;
        seed_workflow(&db).await;
        let done_sub = add_subscription(&db, 10, subscription::ACTIVE).await;
        add_delivery(&db, "del-done", 10, &done_sub, delivery::DONE).await;
        let active_sub = add_subscription(&db, 11, subscription::ACTIVE).await;
        add_delivery(&db, "del-active", 11, &active_sub, delivery::PENDING).await;

        let audience = service(&db, Arc::new(FakeTelegramGateway::new()));

        let subscription = repos::get_subscription(&db.pool, &done_sub)
            .await
            .unwrap()
            .unwrap();
        audience.unsubscribe(&subscription).await.unwrap();
        assert_eq!(
            repos::get_delivery(&db.pool, "del-done")
                .await
                .unwrap()
                .unwrap()
                .status,
            delivery::DONE_UNSUBSCRIBED
        );
        assert_eq!(
            repos::get_subscription(&db.pool, &done_sub)
                .await
                .unwrap()
                .unwrap()
                .status,
            subscription::UNSUBSCRIBED
        );

        let subscription = repos::get_subscription(&db.pool, &active_sub)
            .await
            .unwrap()
            .unwrap();
        audience.unsubscribe(&subscription).await.unwrap();
        assert_eq!(
            repos::get_delivery(&db.pool, "del-active")
                .await
                .unwrap()
                .unwrap()
                .status,
            delivery::UNSUBSCRIBED
        );
        db.cleanup().await;
    }
}
