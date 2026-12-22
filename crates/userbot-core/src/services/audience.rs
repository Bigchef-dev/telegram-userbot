//! Gestion de l'audience : abonnements et annulation des envois actifs.
//!
//! Ce service est le seul à modifier `subscriptions` et à annuler les `deliveries`
//! d'une audience (cf. plan, `PollAudienceService`).

use std::sync::Arc;

use sqlx::SqlitePool;

use crate::db::repos;
use crate::domain::TelegramUserId;
use crate::domain::status::{delivery, subscription};
use crate::error::CoreError;
use crate::telegram::TelegramGateway;
use crate::time::TimestampMillis;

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

#[derive(Clone)]
pub struct PollAudienceService {
    pool: SqlitePool,
    telegram: Arc<dyn TelegramGateway>,
}

impl PollAudienceService {
    pub fn new(pool: SqlitePool, telegram: Arc<dyn TelegramGateway>) -> Self {
        Self { pool, telegram }
    }

    /// Point d'entrée unique pour rattacher un utilisateur à un rappel : crée l'utilisateur
    /// et l'abonnement si nécessaire, réactive un abonnement désinscrit.
    pub async fn ensure_subscriber(
        &self,
        user_id: TelegramUserId,
        workflow_id: &str,
        options: EnsureSubscriberOptions,
    ) -> Result<SubscriberOutcome, CoreError> {
        let now = TimestampMillis::now();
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
        repos::cancel_deliveries_and_tasks(
            &self.pool,
            &ids,
            delivery_status,
            TimestampMillis::now(),
        )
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
        let now = TimestampMillis::now();
        repos::clear_pointers_for_ref(&self.pool, ext_ref, now).await?;
        repos::delete_workflow_data(&self.pool, workflow_id).await
    }
}
