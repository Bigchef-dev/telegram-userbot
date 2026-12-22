//! Gestion de l'audience : abonnements et annulation des envois actifs.
//!
//! Ce service est le seul à modifier `subscriptions` et à annuler les `deliveries`
//! d'une audience (cf. plan, `PollAudienceService`).

use sqlx::SqlitePool;

use crate::db::repos;
use crate::domain::TelegramUserId;
use crate::domain::status::{delivery, subscription};
use crate::error::CoreError;
use crate::time::TimestampMillis;

#[derive(Clone)]
pub struct PollAudienceService {
    pool: SqlitePool,
}

impl PollAudienceService {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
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
}
