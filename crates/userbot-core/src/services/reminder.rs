//! Service des rappels liés aux options de sondage (`.rappel`, `.uncible`).

use std::collections::HashSet;
use std::sync::Arc;

use sqlx::SqlitePool;

use crate::clock::Clock;
use crate::commands::CommandContext;
use crate::commands::reply::{CommandReply, TextBuilder};
use crate::db::models::{
    DeliveryRow, ExecutionTaskRow, SubscriptionRow, TriggerRow, WorkflowRow, WorkflowStepRow,
};
use crate::db::repos;
use crate::domain::status::{
    OptionStatus, action_type, delivery, delivery_display_timestamp, delivery_mode,
    delivery_status_label, subscription, task, trigger_type,
};
use crate::domain::{ChatId, Entity, MessageId, SendMessageRequest, TelegramUserId};
use crate::error::CoreError;
use crate::schedule::{ScheduleClock, ScheduleError};
use crate::services::audience::{EnsureSubscriberOptions, PollAudienceService, Recipient};
use crate::services::execution::{ExecutionService, RetryPolicy, send_with_retry};
use crate::services::payload::WorkflowPayload;
use crate::telegram::TelegramGateway;
use crate::telegram::utf16::{slice_entities, truncate_utf16, utf16_len};
use crate::time::TimestampMillis;

/// Délai minimal entre deux envois immédiats du même opérateur.
pub const IMMEDIATE_COOLDOWN_MS: i64 = 5_000;
/// Nombre maximal de destinataires détaillés dans la vue des envois.
pub const OVERVIEW_USER_LIMIT: usize = 30;
/// Longueur maximale de l'aperçu du message dans `.rappel status`.
pub const PREVIEW_MAX_LENGTH: usize = 120;
/// Message d'état quand aucun rappel n'est sélectionné.
pub const NO_CURRENT_REMINDER_TEXT: &str =
    "Aucun rappel courant. Répondez à une option avec .rappel ou utilisez .rappel list.";
/// Texte envoyé aux destinataires en attente quand le message n'est pas encore défini.
pub const PENDING_NOTICE_FALLBACK: &str =
    "Le rappel est en cours de préparation : vous êtes en attente.";

/// Cible d'un rappel résolue depuis une réponse à une option de sondage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReminderTarget {
    /// Référence externe `<pollId>:<base64(option)>`.
    pub ext_ref: String,
    /// Texte de l'option sélectionnée.
    pub option_text: String,
    /// Chat contenant le sondage.
    pub chat_id: ChatId,
    /// Identifiant du message du sondage.
    pub poll_message_id: MessageId,
}

/// Contexte complet du rappel courant d'un utilisateur.
#[derive(Clone, Debug)]
struct ReminderContext {
    trigger: TriggerRow,
    workflow: WorkflowRow,
    step: WorkflowStepRow,
    payload: WorkflowPayload,
}

/// Profil affichable résolu (nom, username et identifiant).
#[derive(Clone, Debug, PartialEq, Eq)]
struct ResolvedProfile {
    name: String,
    username: Option<String>,
    user_id: i64,
}

pub struct ReminderService {
    pool: SqlitePool,
    telegram: Arc<dyn TelegramGateway>,
    audience: Arc<PollAudienceService>,
    execution: Arc<ExecutionService>,
    clock: Clock,
    schedule: ScheduleClock,
}

impl ReminderService {
    pub fn new(
        pool: SqlitePool,
        telegram: Arc<dyn TelegramGateway>,
        clock: Clock,
        schedule: ScheduleClock,
    ) -> Self {
        let audience = Arc::new(PollAudienceService::new(
            pool.clone(),
            telegram.clone(),
            clock.clone(),
        ));
        let execution = Arc::new(ExecutionService::new(
            pool.clone(),
            telegram.clone(),
            clock.clone(),
        ));
        Self {
            pool,
            telegram,
            audience,
            execution,
            clock,
            schedule,
        }
    }

    /// Horloge des services (instant courant).
    pub fn clock(&self) -> &Clock {
        &self.clock
    }

    /// Fuseau et formatage des dates de planification.
    pub fn schedule_clock(&self) -> &ScheduleClock {
        &self.schedule
    }

    /// Interprète une saisie de date (`.rappel planifier`) dans le fuseau configuré.
    pub fn parse_schedule(&self, input: &str) -> Result<TimestampMillis, ScheduleError> {
        self.schedule.parse(input, self.clock.now())
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub fn telegram(&self) -> &Arc<dyn TelegramGateway> {
        &self.telegram
    }

    pub fn audience(&self) -> &Arc<PollAudienceService> {
        &self.audience
    }

    pub fn execution(&self) -> &Arc<ExecutionService> {
        &self.execution
    }

    /// Résout le sondage et l'option depuis le message répondu par la commande.
    pub async fn resolve_from_reply(
        &self,
        context: &CommandContext,
    ) -> Result<ReminderTarget, CoreError> {
        let reply = context
            .reply
            .as_ref()
            .ok_or_else(|| not_found("Répondez à une option de sondage avec .rappel."))?;
        let poll_option = reply
            .poll_option
            .as_ref()
            .ok_or_else(|| not_found("Répondez à une option de sondage avec .rappel."))?;
        let poll_message_id = reply
            .message_id
            .ok_or_else(|| not_found("Message du sondage introuvable."))?;

        let snapshot = self
            .telegram
            .get_poll_message(context.chat_id, poll_message_id)
            .await?
            .ok_or_else(|| not_found("Le message parent n’est pas un sondage."))?;

        let selected = snapshot
            .options
            .iter()
            .find(|option| &option.option == poll_option)
            .ok_or_else(|| not_found("Option de sondage introuvable."))?;

        Ok(ReminderTarget {
            ext_ref: format!("{}:{}", snapshot.poll_id, selected.option.to_base64()),
            option_text: selected.text.clone(),
            chat_id: context.chat_id,
            poll_message_id,
        })
    }

    /// Sélectionne le rappel d'une option en réponse à un sondage (`.rappel`).
    pub async fn select_from_reply(
        &self,
        user_id: TelegramUserId,
        context: &CommandContext,
    ) -> Result<String, CoreError> {
        let target = self.resolve_from_reply(context).await?;
        let workflow_id = self.upsert_workflow(&target).await?;
        let profile = self
            .telegram
            .get_profile(user_id)
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        self.audience
            .ensure_subscriber(
                user_id,
                &workflow_id,
                EnsureSubscriberOptions {
                    current_reminder_ref: Some(target.ext_ref.clone()),
                    display_name: profile.display_name,
                    username: profile.username,
                },
            )
            .await?;
        tracing::info!(
            event = "reminder.selected",
            userId = user_id.0,
            workflowId = %workflow_id,
            extRef = %target.ext_ref,
            "reminder.selected"
        );
        Ok(format!("Rappel sélectionné : {}", target.option_text))
    }

    /// Liste les rappels actifs, avec une flèche devant le rappel courant.
    pub async fn list(&self, user_id: TelegramUserId) -> Result<String, CoreError> {
        let reminders =
            repos::list_active_triggers_with_workflow(&self.pool, trigger_type::POLL_OPTION)
                .await?;
        if reminders.is_empty() {
            return Ok("Aucun rappel configuré.".to_owned());
        }
        let current = self.current_ref(user_id).await?;
        Ok(reminders
            .iter()
            .enumerate()
            .map(|(index, (trigger, workflow))| {
                let marker = if Some(trigger.ext_ref.as_str()) == current.as_deref() {
                    "→"
                } else {
                    " "
                };
                format!("{marker} {}. {}", index + 1, workflow.nom)
            })
            .collect::<Vec<_>>()
            .join("\n"))
    }

    /// Sélectionne le rappel à la position `index` (1-based) de `.rappel list`.
    pub async fn select_by_index(
        &self,
        user_id: TelegramUserId,
        index: i64,
    ) -> Result<String, CoreError> {
        let reminders =
            repos::list_active_triggers_with_workflow(&self.pool, trigger_type::POLL_OPTION)
                .await?;
        let position = usize::try_from(index - 1).ok().filter(|_| index >= 1);
        let Some((trigger, workflow)) = position.and_then(|position| reminders.get(position))
        else {
            return Err(not_found(&format!("Aucun rappel à la position {index}.")));
        };
        self.audience
            .ensure_subscriber(
                user_id,
                &workflow.id,
                EnsureSubscriberOptions {
                    current_reminder_ref: Some(trigger.ext_ref.clone()),
                    ..EnsureSubscriberOptions::default()
                },
            )
            .await?;
        Ok(format!("Rappel courant : {}", workflow.nom))
    }

    /// Change l'état de l'option du rappel courant (`.rappel set`).
    pub async fn set_option_status(
        &self,
        user_id: TelegramUserId,
        input: &str,
    ) -> Result<String, CoreError> {
        let Some(status) = OptionStatus::parse(input) else {
            let accepted = OptionStatus::ALL
                .iter()
                .map(|value| value.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Ok(format!(
                "État inconnu : {input}\nValeurs acceptées : {accepted}"
            ));
        };

        let context = self.current_context(user_id).await?;
        let previous = OptionStatus::label(&context.trigger.status);
        repos::update_trigger_status(&self.pool, &context.trigger.id, status.as_str()).await?;
        tracing::info!(
            event = "option.status_changed",
            userId = user_id.0,
            triggerId = %context.trigger.id,
            previous = previous,
            status = status.as_str(),
            "option.status_changed"
        );

        let mut lines = vec![
            format!("État de l'option : {previous} → {}", status.as_str()),
            format!("Rappel courant : {}", context.workflow.nom),
        ];
        if status == OptionStatus::EnCours && previous != OptionStatus::EnCours.as_str() {
            lines.push(self.notify_pending_recipients(&context).await?);
        }
        Ok(lines.join("\n"))
    }

    /// Prévient les destinataires qui n'ont encore reçu aucun envoi pour cette option.
    async fn notify_pending_recipients(
        &self,
        context: &ReminderContext,
    ) -> Result<String, CoreError> {
        let recipients = self
            .audience
            .active_recipients(&context.workflow.id)
            .await?;
        if recipients.is_empty() {
            return Ok("Aucun destinataire à prévenir.".to_owned());
        }
        let delivered: HashSet<String> =
            repos::list_delivered_subscription_ids(&self.pool, &context.trigger.id)
                .await?
                .into_iter()
                .collect();
        let pending: Vec<&Recipient> = recipients
            .iter()
            .filter(|recipient| !delivered.contains(&recipient.subscription_id))
            .collect();
        if pending.is_empty() {
            return Ok("Tous les destinataires ont déjà été contactés.".to_owned());
        }

        let trimmed = context.payload.text.trim();
        let text = if trimmed.is_empty() {
            PENDING_NOTICE_FALLBACK
        } else {
            trimmed
        };
        let mut sent = 0_usize;
        for recipient in &pending {
            let request = SendMessageRequest {
                chat_id: ChatId(recipient.user_id.0),
                text: text.to_owned(),
                entities: Vec::new(),
                reply_to: None,
                link_preview: true,
            };
            match send_with_retry(self.telegram.as_ref(), request, RetryPolicy::default()).await {
                Ok(_) => sent += 1,
                Err(error) => tracing::warn!(
                    event = "option.pending_notice_failed",
                    userId = recipient.user_id.0,
                    triggerId = %context.trigger.id,
                    err = %error,
                    "option.pending_notice_failed"
                ),
            }
        }
        Ok(format!("En attente prévenu(s) : {sent}/{}.", pending.len()))
    }

    /// Vue détaillée du rappel courant (`.rappel status`).
    pub async fn status(&self, user_id: TelegramUserId) -> Result<CommandReply, CoreError> {
        let Some(ref_value) = self.current_ref(user_id).await? else {
            return Ok(CommandReply::text(NO_CURRENT_REMINDER_TEXT));
        };
        let context = self.current_context(user_id).await?;
        let upcoming =
            repos::latest_delivery_by_created(&self.pool, &context.trigger.id, delivery::ACTIVE)
                .await?;
        let last =
            repos::latest_delivery_by_updated(&self.pool, &context.trigger.id, delivery::TERMINAL)
                .await?;

        let builder = TextBuilder::new()
            .line(format!("Rappel courant : {}", context.workflow.nom))
            .line(format!(
                "État de l'option : {}",
                OptionStatus::label(&context.trigger.status)
            ))
            .line(format!("Option : {ref_value}"))
            .line(format!("Message : {}", preview_text(&context.payload.text)))
            .line(format!(
                "Envoi : {}",
                if context.payload.send {
                    "activé"
                } else {
                    "désactivé"
                }
            ))
            .line(format!(
                "Prochain envoi : {}",
                upcoming.as_ref().map_or_else(
                    || "aucun".to_owned(),
                    |delivery| format_date(delivery_display_timestamp(delivery))
                )
            ))
            .line(format!(
                "Dernier envoi : {}",
                match last.as_ref() {
                    Some(delivery) => format!(
                        "{} ({})",
                        delivery_status_label(&delivery.status),
                        format_date(delivery_display_timestamp(delivery))
                    ),
                    None => "aucun".to_owned(),
                }
            ))
            .blank_line();
        let overview = self.delivery_overview(&context.trigger).await?;
        Ok(builder.append(overview).build())
    }

    /// Tableau de bord des envois pour l'option d'un déclencheur.
    async fn delivery_overview(&self, trigger: &TriggerRow) -> Result<CommandReply, CoreError> {
        let self_id = self.telegram.self_id().await?;
        let subscriptions = self
            .audience
            .subscriptions_in_statuses(
                &trigger.workflow_id,
                &[
                    subscription::ACTIVE,
                    subscription::OPT_OUT,
                    subscription::UNSUBSCRIBED,
                ],
            )
            .await?;
        let mut recipients: Vec<SubscriptionRow> = subscriptions
            .into_iter()
            .filter(|subscription| self_id.map(|id| id.0) != Some(subscription.user_id))
            .collect();
        recipients.sort_by_key(|subscription| subscription.created_at);
        if recipients.is_empty() {
            return Ok(CommandReply::text(
                "Envois des utilisateurs (0) : aucun destinataire.",
            ));
        }

        let mut rows = Vec::with_capacity(recipients.len());
        for subscription in &recipients {
            let delivery =
                repos::latest_delivery_for_subscription(&self.pool, &subscription.id).await?;
            let label = user_status_label(&subscription.status, delivery.as_ref());
            rows.push((subscription, delivery, label));
        }

        let mut builder = TextBuilder::new()
            .line(format!("Envois des utilisateurs ({}) :", rows.len()))
            .line(overview_summary(&rows));

        for (index, (_, delivery, label)) in rows.iter().take(OVERVIEW_USER_LIMIT).enumerate() {
            let profile = self.resolve_profile(recipients[index].user_id).await?;
            builder = builder
                .push_label(&profile.name, Some(&user_link(&profile)))
                .line(match delivery {
                    Some(delivery) => format!(
                        " — {label} ({})",
                        format_date(delivery_display_timestamp(delivery))
                    ),
                    None => format!(" — {label}"),
                });
        }
        if rows.len() > OVERVIEW_USER_LIMIT {
            builder = builder.line(format!(
                "… et {} autre(s).",
                rows.len() - OVERVIEW_USER_LIMIT
            ));
        }
        Ok(builder.build())
    }

    /// Profil d'un utilisateur, complété via Telegram et mis en cache si nécessaire.
    async fn resolve_profile(&self, user_id: i64) -> Result<ResolvedProfile, CoreError> {
        let user = repos::get_user(&self.pool, user_id).await?;
        let mut display_name = user.as_ref().and_then(|user| user.display_name.clone());
        let mut username = user.as_ref().and_then(|user| user.username.clone());

        if display_name.is_none() || username.is_none() {
            let profile = self
                .telegram
                .get_profile(TelegramUserId(user_id))
                .await
                .ok()
                .flatten();
            if let Some(profile) = profile {
                display_name = profile.display_name.or(display_name);
                username = profile.username.or(username);
                let now = self.clock.now();
                if repos::update_user_profile(
                    &self.pool,
                    user_id,
                    username.as_deref(),
                    display_name.as_deref(),
                    now,
                )
                .await
                .is_err()
                {
                    // Cache de profil best-effort : l'affichage ne doit pas échouer.
                }
            }
        }

        Ok(ResolvedProfile {
            name: user_label(username.as_deref(), display_name.as_deref(), user_id),
            username,
            user_id,
        })
    }

    /// Liste les utilisateurs enregistrés et l'état de leur rappel courant (`.rappel users`).
    pub async fn users(&self, limit: i64) -> Result<CommandReply, CoreError> {
        let self_id = self.telegram.self_id().await?;
        let users = repos::list_users(&self.pool, limit).await?;
        let visible: Vec<_> = users
            .into_iter()
            .filter(|user| self_id.map(|id| id.0) != Some(user.id_telegram))
            .collect();
        if visible.is_empty() {
            return Ok(CommandReply::text("Aucun utilisateur enregistré."));
        }

        let mut rows = Vec::with_capacity(visible.len());
        for user in visible {
            let subscriptions =
                repos::list_subscriptions_by_user(&self.pool, user.id_telegram).await?;
            let mut matched: Option<SubscriptionRow> = None;
            for subscription in subscriptions {
                let triggers =
                    repos::list_triggers_by_workflow(&self.pool, &subscription.workflow_id).await?;
                if let Some(ext_ref) = user.current_reminder_ref.as_deref()
                    && triggers.iter().any(|trigger| trigger.ext_ref == ext_ref)
                {
                    matched = Some(subscription);
                    break;
                }
            }
            rows.push((user, matched));
        }
        rows.sort_by_key(|(user, subscription)| {
            subscription
                .as_ref()
                .map_or(user.created_at, |subscription| subscription.created_at)
        });

        let mut builder = TextBuilder::new();
        for (user, subscription) in rows {
            let reminder = match subscription.as_ref() {
                Some(subscription) => repos::get_workflow(&self.pool, &subscription.workflow_id)
                    .await?
                    .map_or_else(|| "aucun rappel".to_owned(), |workflow| workflow.nom),
                None => "aucun rappel".to_owned(),
            };
            let delivery = match subscription.as_ref() {
                Some(subscription) => {
                    repos::latest_delivery_for_subscription(&self.pool, &subscription.id).await?
                }
                None => None,
            };
            let label = subscription
                .as_ref()
                .map(|subscription| user_status_label(&subscription.status, delivery.as_ref()));
            let delivery_text = match (subscription.as_ref(), delivery.as_ref()) {
                (Some(_), Some(delivery)) => format!(
                    "{} ({})",
                    label.unwrap_or("EN_ATTENTE"),
                    format_date(delivery_display_timestamp(delivery))
                ),
                (Some(_), None) if label == Some("EN_ATTENTE") => "aucun envoi".to_owned(),
                (Some(_), None) => label.unwrap_or("aucun envoi").to_owned(),
                (None, _) => "aucun envoi".to_owned(),
            };
            let name = user_label(
                user.username.as_deref(),
                user.display_name.as_deref(),
                user.id_telegram,
            );
            let link = user_link_from_fields(user.username.as_deref(), user.id_telegram);
            builder = builder
                .push_label(name, Some(&link))
                .line(format!(" — {reminder} — {delivery_text}"));
        }
        Ok(builder.build())
    }

    /// Oublie le rappel courant sans le supprimer (`.rappel forget`).
    pub async fn forget(&self, user_id: TelegramUserId) -> Result<String, CoreError> {
        let Some(ref_value) = self.current_ref(user_id).await? else {
            return Ok("Aucun rappel courant à oublier.".to_owned());
        };
        let context = self.current_context(user_id).await?;
        self.audience
            .cancel_workflow_active(&context.workflow.id, delivery::CANCELLED)
            .await?;
        repos::update_current_reminder_ref(&self.pool, user_id.0, None, self.clock.now()).await?;
        tracing::info!(
            event = "reminder.forgotten",
            userId = user_id.0,
            extRef = %ref_value,
            "reminder.forgotten"
        );
        Ok(format!("Rappel oublié : {}", context.workflow.nom))
    }

    /// Supprime définitivement le rappel courant et toutes ses données (`.rappel delete`).
    pub async fn delete(&self, user_id: TelegramUserId) -> Result<String, CoreError> {
        let Some(ref_value) = self.current_ref(user_id).await? else {
            return Ok("Aucun rappel courant à supprimer.".to_owned());
        };
        let Some(trigger) =
            repos::find_trigger(&self.pool, trigger_type::POLL_OPTION, &ref_value).await?
        else {
            repos::update_current_reminder_ref(&self.pool, user_id.0, None, self.clock.now())
                .await?;
            return Ok("Le rappel courant n’existe plus.".to_owned());
        };
        let workflow = repos::get_workflow(&self.pool, &trigger.workflow_id).await?;
        self.audience
            .delete_workflow_data(&trigger.workflow_id, &ref_value)
            .await?;
        tracing::info!(
            event = "reminder.deleted",
            userId = user_id.0,
            workflowId = %trigger.workflow_id,
            extRef = %ref_value,
            "reminder.deleted"
        );
        Ok(format!(
            "Rappel supprimé définitivement : {}",
            workflow.map_or_else(|| trigger.workflow_id.clone(), |workflow| workflow.nom)
        ))
    }

    /// Désinscrit l'utilisateur du rappel de l'option répondue (`.uncible`).
    ///
    /// Annule ses envois actifs, passe l'abonnement en `OPT_OUT` et efface son pointeur
    /// `current_reminder_ref` s'il pointait sur ce rappel. Le déclencheur global n'est pas
    /// désactivé (même comportement que la version NestJS).
    pub async fn remove_from_reply(
        &self,
        user_id: TelegramUserId,
        context: &CommandContext,
    ) -> Result<String, CoreError> {
        let target = self.resolve_from_reply(context).await?;

        if let Some(trigger) =
            repos::find_trigger(&self.pool, trigger_type::POLL_OPTION, &target.ext_ref).await?
        {
            self.audience
                .mark_opt_out(user_id, &trigger.workflow_id)
                .await?;
            tracing::info!(
                event = "reminder.opt_out",
                userId = user_id.0,
                workflowId = %trigger.workflow_id,
                extRef = %target.ext_ref,
                "reminder.opt_out"
            );
        }

        if let Some(user) = repos::get_user(&self.pool, user_id.0).await?
            && user.current_reminder_ref.as_deref() == Some(target.ext_ref.as_str())
        {
            repos::update_current_reminder_ref(&self.pool, user_id.0, None, self.clock.now())
                .await?;
        }

        Ok(format!("Rappel supprimé : {}", target.option_text))
    }

    /// Enregistre le texte du rappel courant (`.rappel msg`).
    pub async fn configure_message(
        &self,
        user_id: TelegramUserId,
        text: &str,
        entities: Option<Vec<Entity>>,
    ) -> Result<(), CoreError> {
        let context = self.current_context(user_id).await?;
        let mut payload = context.payload;
        payload.text = text.to_owned();
        payload.entities = entities.unwrap_or_default();
        repos::update_workflow_step_payload(&self.pool, &context.step.id, &payload.to_json()?).await
    }

    /// Envoie immédiatement le rappel courant à tous les destinataires actifs (`.rappel send`).
    pub async fn send(&self, user_id: TelegramUserId) -> Result<String, CoreError> {
        let remaining = self.remaining_cooldown_seconds(user_id).await?;
        if remaining > 0 {
            return Ok(format!(
                "Anti-spam : patientez encore {remaining} s avant un nouvel envoi."
            ));
        }

        let context = self.current_context(user_id).await?;
        if context.payload.text.is_empty() {
            return Err(not_found(
                "Définissez d’abord le message avec .rappel msg <message>.",
            ));
        }
        let recipients = self
            .audience
            .active_recipients(&context.workflow.id)
            .await?;
        if recipients.is_empty() {
            return Ok("Aucun destinataire pour ce rappel.".to_owned());
        }

        self.audience
            .cancel_workflow_active(&context.workflow.id, delivery::CANCELLED)
            .await?;

        let now = self.clock.now();
        let mut payload = context.payload.clone();
        payload.send = true;
        payload.scheduled_message_id = None;
        payload.scheduled_for = None;

        let pairs = build_delivery_pairs(
            &recipients,
            &context.trigger.id,
            &context.step.id,
            now,
            delivery_mode::IMMEDIATE,
            delivery::PENDING,
            None,
            now,
        );
        repos::stage_deliveries(
            &self.pool,
            &pairs,
            Some((&context.step.id, &payload.to_json()?)),
            Some((user_id.0, now)),
            now,
        )
        .await?;
        self.advance_trigger_status(&context.trigger, OptionStatus::EnCours)
            .await?;

        tracing::info!(
            event = "reminder.send_requested",
            userId = user_id.0,
            workflowId = %context.workflow.id,
            recipients = recipients.len(),
            "reminder.send_requested"
        );
        for (_, task) in &pairs {
            self.execution.execute(&task.id).await?;
        }
        Ok("Rappel en cours d’envoi.".to_owned())
    }

    /// Planifie le rappel courant pour une date future (`.rappel planifier`).
    pub async fn plan(
        &self,
        user_id: TelegramUserId,
        run_at: TimestampMillis,
    ) -> Result<String, CoreError> {
        let now = self.clock.now();
        if run_at.0 < now.0 + 60_000 {
            return Err(not_found(
                "La date de planification doit être au moins 1 minute dans le futur.",
            ));
        }

        let context = self.current_context(user_id).await?;
        if context.payload.text.is_empty() {
            return Err(not_found(
                "Définissez d’abord le message avec .rappel msg <message>.",
            ));
        }
        let recipients = self
            .audience
            .active_recipients(&context.workflow.id)
            .await?;
        if recipients.is_empty() {
            return Ok("Aucun destinataire pour ce rappel.".to_owned());
        }

        self.audience
            .cancel_workflow_active(&context.workflow.id, delivery::CANCELLED)
            .await?;

        let mut payload = context.payload.clone();
        payload.send = true;
        payload.scheduled_for = Some(run_at.to_rfc3339());
        payload.scheduled_message_id = None;

        let pairs = build_delivery_pairs(
            &recipients,
            &context.trigger.id,
            &context.step.id,
            run_at,
            delivery_mode::SCHEDULED,
            delivery::SCHEDULED,
            None,
            now,
        );
        repos::stage_deliveries(
            &self.pool,
            &pairs,
            Some((&context.step.id, &payload.to_json()?)),
            None,
            now,
        )
        .await?;
        self.advance_trigger_status(&context.trigger, OptionStatus::Scheduled)
            .await?;

        tracing::info!(
            event = "reminder.scheduled",
            userId = user_id.0,
            workflowId = %context.workflow.id,
            recipients = recipients.len(),
            runAt = %run_at.to_rfc3339(),
            "reminder.scheduled"
        );
        Ok(format!(
            "Rappel planifié pour {} destinataire(s) {}.",
            recipients.len(),
            self.schedule.describe(run_at)
        ))
    }

    /// Passe l'option au statut demandé, sauf si elle est déjà `FERME` (jamais dégradé).
    async fn advance_trigger_status(
        &self,
        trigger: &TriggerRow,
        status: OptionStatus,
    ) -> Result<(), CoreError> {
        if trigger.status == OptionStatus::Ferme.as_str() {
            return Ok(());
        }
        repos::update_trigger_status(&self.pool, &trigger.id, status.as_str()).await
    }

    async fn remaining_cooldown_seconds(&self, user_id: TelegramUserId) -> Result<i64, CoreError> {
        let Some(user) = repos::get_user(&self.pool, user_id.0).await? else {
            return Ok(0);
        };
        let Some(last) = user.last_immediate_send_at else {
            return Ok(0);
        };
        let elapsed = self.clock.now().0 - last.0;
        if elapsed >= IMMEDIATE_COOLDOWN_MS {
            return Ok(0);
        }
        Ok((IMMEDIATE_COOLDOWN_MS - elapsed + 999) / 1000)
    }

    async fn current_ref(&self, user_id: TelegramUserId) -> Result<Option<String>, CoreError> {
        Ok(repos::get_user(&self.pool, user_id.0)
            .await?
            .and_then(|user| user.current_reminder_ref))
    }

    async fn current_context(&self, user_id: TelegramUserId) -> Result<ReminderContext, CoreError> {
        let ref_value = self
            .current_ref(user_id)
            .await?
            .ok_or_else(|| not_found(NO_CURRENT_REMINDER_TEXT))?;
        let trigger = repos::find_trigger(&self.pool, trigger_type::POLL_OPTION, &ref_value)
            .await?
            .filter(|trigger| trigger.is_active)
            .ok_or_else(|| not_found("Le rappel courant n’existe plus. Utilisez .rappel list."))?;
        let workflow = repos::get_workflow(&self.pool, &trigger.workflow_id)
            .await?
            .ok_or_else(|| not_found("Le rappel courant n’existe plus. Utilisez .rappel list."))?;
        let step = repos::list_steps_by_workflow(&self.pool, &workflow.id)
            .await?
            .into_iter()
            .find(|step| step.action_type == action_type::SEND_MESSAGE)
            .ok_or_else(|| not_found("Étape d’envoi introuvable pour ce rappel."))?;
        if repos::find_subscription(&self.pool, user_id.0, &workflow.id)
            .await?
            .is_none()
        {
            return Err(not_found(
                "Rappel non sélectionné : répondez à l’option avec .rappel.",
            ));
        }
        let payload = WorkflowPayload::parse(&step.config_payload)?;
        Ok(ReminderContext {
            trigger,
            workflow,
            step,
            payload,
        })
    }

    async fn upsert_workflow(&self, target: &ReminderTarget) -> Result<String, CoreError> {
        if let Some(existing) =
            repos::find_trigger(&self.pool, trigger_type::POLL_OPTION, &target.ext_ref).await?
        {
            if !existing.is_active {
                repos::update_trigger_is_active(&self.pool, &existing.id, true).await?;
            }
            return Ok(existing.workflow_id);
        }

        let workflow_id = uuid::Uuid::new_v4().to_string();
        let trigger_id = uuid::Uuid::new_v4().to_string();
        let step = WorkflowStepRow {
            id: uuid::Uuid::new_v4().to_string(),
            workflow_id: workflow_id.clone(),
            step_order: 1,
            action_type: action_type::SEND_MESSAGE.to_owned(),
            config_payload: WorkflowPayload::for_reminder(target.chat_id, target.poll_message_id)
                .to_json()?,
        };
        repos::create_reminder_workflow(
            &self.pool,
            &workflow_id,
            &format!("Rappel - {}", target.option_text),
            &trigger_id,
            &target.ext_ref,
            &step,
        )
        .await?;
        Ok(workflow_id)
    }
}

/// Fabrique les envois et tâches d'un rappel, sans les insérer.
#[allow(clippy::too_many_arguments)]
fn build_delivery_pairs(
    recipients: &[Recipient],
    trigger_id: &str,
    step_id: &str,
    run_at: TimestampMillis,
    mode: &str,
    delivery_status: &str,
    run_id: Option<&str>,
    now: TimestampMillis,
) -> Vec<(DeliveryRow, ExecutionTaskRow)> {
    recipients
        .iter()
        .map(|recipient| {
            let delivery_id = uuid::Uuid::new_v4().to_string();
            let task_id = uuid::Uuid::new_v4().to_string();
            let delivery = DeliveryRow {
                id: delivery_id.clone(),
                user_id: recipient.user_id.0,
                trigger_id: trigger_id.to_owned(),
                subscription_id: recipient.subscription_id.clone(),
                step_id: step_id.to_owned(),
                mode: mode.to_owned(),
                status: delivery_status.to_owned(),
                chat_id: Some(recipient.user_id.0.to_string()),
                run_id: run_id.map(ToOwned::to_owned),
                external_message_id: None,
                scheduled_for: Some(run_at),
                sent_at: None,
                attempts: 0,
                last_error: None,
                created_at: now,
                updated_at: now,
            };
            let task = ExecutionTaskRow {
                id: task_id,
                subscription_id: recipient.subscription_id.clone(),
                step_id: step_id.to_owned(),
                run_at,
                status: task::PENDING.to_owned(),
                attempts: 0,
                external_id: None,
                delivery_id: Some(delivery_id),
                created_at: now,
                updated_at: now,
            };
            (delivery, task)
        })
        .collect()
}

/// Libellé d'un utilisateur : `@username`, sinon le nom affiché, sinon `#id`.
fn user_label(username: Option<&str>, display_name: Option<&str>, user_id: i64) -> String {
    if let Some(username) = username
        && !username.is_empty()
    {
        return format!("@{username}");
    }
    match display_name {
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => format!("#{user_id}"),
    }
}

/// Lien de profil : `t.me` si `@username`, sinon lien interne par identifiant.
fn user_link_from_fields(username: Option<&str>, user_id: i64) -> String {
    match username {
        Some(username) if !username.is_empty() => format!("https://t.me/{username}"),
        _ => format!("tg://user?id={user_id}"),
    }
}

fn user_link(profile: &ResolvedProfile) -> String {
    user_link_from_fields(profile.username.as_deref(), profile.user_id)
}

/// Statut affiché pour un abonné : croise le statut de l'abonnement et le dernier envoi.
fn user_status_label(subscription_status: &str, delivery: Option<&DeliveryRow>) -> &'static str {
    let unsubscribed = subscription_status == subscription::UNSUBSCRIBED
        || subscription_status == subscription::OPT_OUT;
    if unsubscribed {
        if delivery.is_some_and(|delivery| {
            delivery.status == delivery::DONE || delivery.status == delivery::DONE_UNSUBSCRIBED
        }) {
            return "DONE_UNSUBSCRIBED";
        }
        return "UNSUBSCRIBED";
    }
    if let Some(delivery) = delivery
        && delivery.status != delivery::UNSUBSCRIBED
        && delivery.status != delivery::DONE_UNSUBSCRIBED
    {
        return delivery_status_label(&delivery.status);
    }
    "EN_ATTENTE"
}

/// Résumé décompté des statuts affichés dans la vue des envois.
fn overview_summary(rows: &[(&SubscriptionRow, Option<DeliveryRow>, &'static str)]) -> String {
    let labels = [
        "DONE",
        "SCHEDULED",
        "FAILED",
        "EN_COURS",
        "EN_ATTENTE",
        "UNSUBSCRIBED",
        "DONE_UNSUBSCRIBED",
        "ANNULÉ",
    ];
    labels
        .iter()
        .map(|label| {
            let count = rows
                .iter()
                .filter(|(_, _, row_label)| row_label == label)
                .count();
            format!("{label}: {count}")
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Aperçu lisible du message du rappel (« non défini » s'il est vide).
pub fn preview_text(text: &str) -> String {
    if text.trim().is_empty() {
        return "non défini".to_owned();
    }
    let single = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if utf16_len(&single) > PREVIEW_MAX_LENGTH {
        let (sliced, _) = truncate_utf16(&single, PREVIEW_MAX_LENGTH - 1);
        return format!("« {sliced}… »");
    }
    format!("« {single} »")
}

fn format_date(timestamp: TimestampMillis) -> String {
    timestamp.to_rfc3339()
}

/// Entités du message de commande alignées sur le texte du rappel (suffixe du message).
pub fn reply_text_entities(
    full_text: &str,
    text: &str,
    entities: &[Entity],
) -> Option<Vec<Entity>> {
    if text.is_empty() || entities.is_empty() {
        return None;
    }
    let trimmed = utf16_len(full_text.trim_end());
    let start = trimmed.checked_sub(utf16_len(text));
    slice_entities(entities, full_text, text, start)
}

fn not_found(message: &str) -> CoreError {
    CoreError::NotFound(message.to_owned())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::CommandContext;
    use crate::db::models::{
        DeliveryRow, ExecutionTaskRow, SubscriptionRow, TriggerRow, WorkflowStepRow,
    };
    use crate::db::repos::{
        insert_delivery, insert_execution_task, insert_subscription, insert_trigger, insert_user,
        insert_workflow, insert_workflow_step,
    };
    use crate::domain::status::{delivery, subscription, task};
    use crate::domain::{
        Entity, MessageId, OptionBytes, PollOptionSnapshot, PollSnapshot, PollVoters, Profile,
        ReplyRef, TelegramUserId,
    };
    use crate::telegram::TelegramGateway;
    use crate::test_support::{FakeTelegramGateway, TestDb};

    const POLL_ID: i64 = 777;
    const CHAT_ID: ChatId = ChatId(-100_123);
    const POLL_MESSAGE_ID: MessageId = MessageId(100);

    fn option(value: &str) -> OptionBytes {
        OptionBytes::from_base64(value).unwrap()
    }

    fn poll_snapshot() -> PollSnapshot {
        PollSnapshot {
            poll_id: POLL_ID,
            question: "Question ?".to_owned(),
            options: vec![
                PollOptionSnapshot {
                    option: option("MA=="),
                    text: "Oui".to_owned(),
                },
                PollOptionSnapshot {
                    option: option("MQ=="),
                    text: "Non".to_owned(),
                },
            ],
            public_voters: true,
            closed: false,
            multiple_choice: false,
            quiz: false,
        }
    }

    fn context_with_option(option_base64: &str) -> CommandContext {
        CommandContext {
            user_id: TelegramUserId(42),
            chat_id: CHAT_ID,
            message_id: MessageId(200),
            reply: Some(ReplyRef {
                message_id: Some(POLL_MESSAGE_ID),
                poll_option: Some(option(option_base64)),
            }),
            entities: Vec::<Entity>::new(),
            raw_text: String::new(),
        }
    }

    async fn seed(tag: &str) -> TestDb {
        let db = TestDb::new().await;
        let now = TimestampMillis::now();
        insert_workflow(&db.pool, "wf-1", &format!("Rappel - Oui {tag}"), true)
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
                config_payload: r#"{"send":false,"text":"","replyToOption":true}"#.into(),
            },
        )
        .await
        .unwrap();
        insert_user(&db.pool, 42, now).await.unwrap();
        repos::update_current_reminder_ref(&db.pool, 42, Some("777:MA=="), now)
            .await
            .unwrap();
        insert_subscription(
            &db.pool,
            &SubscriptionRow {
                id: "sub-1".into(),
                user_id: 42,
                workflow_id: "wf-1".into(),
                status: subscription::ACTIVE.into(),
                created_at: now,
            },
        )
        .await
        .unwrap();

        // Un envoi encore actif et un envoi déjà terminé.
        insert_delivery(
            &db.pool,
            &DeliveryRow {
                id: "del-active".into(),
                user_id: 42,
                trigger_id: "trig-1".into(),
                subscription_id: "sub-1".into(),
                step_id: "step-1".into(),
                mode: "IMMEDIATE".into(),
                status: delivery::PENDING.into(),
                chat_id: Some("42".into()),
                run_id: None,
                external_message_id: None,
                scheduled_for: Some(now),
                sent_at: None,
                attempts: 0,
                last_error: None,
                created_at: TimestampMillis(now.0 - 1000),
                updated_at: TimestampMillis(now.0 - 1000),
            },
        )
        .await
        .unwrap();
        insert_delivery(
            &db.pool,
            &DeliveryRow {
                id: "del-done".into(),
                user_id: 42,
                trigger_id: "trig-1".into(),
                subscription_id: "sub-1".into(),
                step_id: "step-1".into(),
                mode: "IMMEDIATE".into(),
                status: delivery::DONE.into(),
                chat_id: Some("42".into()),
                run_id: None,
                external_message_id: None,
                scheduled_for: Some(now),
                sent_at: Some(now),
                attempts: 1,
                last_error: None,
                created_at: now,
                updated_at: now,
            },
        )
        .await
        .unwrap();
        insert_execution_task(
            &db.pool,
            &ExecutionTaskRow {
                id: "task-active".into(),
                subscription_id: "sub-1".into(),
                step_id: "step-1".into(),
                run_at: now,
                status: task::PENDING.into(),
                attempts: 0,
                external_id: None,
                delivery_id: Some("del-active".into()),
                created_at: TimestampMillis(now.0 - 1000),
                updated_at: TimestampMillis(now.0 - 1000),
            },
        )
        .await
        .unwrap();
        db
    }

    fn service(db: &TestDb, gateway: Arc<dyn TelegramGateway>) -> ReminderService {
        ReminderService::new(
            db.pool.clone(),
            gateway,
            Clock::fixed(TimestampMillis(1_792_710_317_916)),
            ScheduleClock::default(),
        )
    }

    #[tokio::test]
    async fn resolves_target_from_reply() {
        let db = seed("resolve").await;
        let gateway = Arc::new(FakeTelegramGateway::new().with_poll(poll_snapshot()));
        let service = service(&db, gateway);
        let target = service
            .resolve_from_reply(&context_with_option("MA=="))
            .await
            .unwrap();
        assert_eq!(target.ext_ref, "777:MA==");
        assert_eq!(target.option_text, "Oui");
        assert_eq!(target.chat_id, CHAT_ID);
        assert_eq!(target.poll_message_id, POLL_MESSAGE_ID);
        db.cleanup().await;
    }

    #[tokio::test]
    async fn rejects_missing_or_unknown_option() {
        let db = seed("notfound").await;
        let gateway = Arc::new(FakeTelegramGateway::new().with_poll(poll_snapshot()));
        let service = service(&db, gateway);

        let no_reply = CommandContext {
            reply: None,
            ..context_with_option("MA==")
        };
        assert!(matches!(
            service.resolve_from_reply(&no_reply).await,
            Err(CoreError::NotFound(message)) if message.contains("Répondez à une option")
        ));

        let unknown = context_with_option("Mg==");
        assert!(matches!(
            service.resolve_from_reply(&unknown).await,
            Err(CoreError::NotFound(message)) if message.contains("Option de sondage introuvable")
        ));
        db.cleanup().await;
    }

    #[tokio::test]
    async fn rejects_reply_target_that_is_not_a_poll() {
        let db = seed("notpoll").await;
        let gateway = Arc::new(FakeTelegramGateway::new());
        let service = service(&db, gateway);
        assert!(matches!(
            service
                .resolve_from_reply(&context_with_option("MA=="))
                .await,
            Err(CoreError::NotFound(message)) if message.contains("n’est pas un sondage")
        ));
        db.cleanup().await;
    }

    #[tokio::test]
    async fn status_lists_voters_after_poll_sync() {
        let db = seed("synced").await;
        repos::update_workflow_step_payload(
            &db.pool,
            "step-1",
            r#"{"send":false,"text":"","replyToOption":true,"chatId":"-100123","pollMessageId":100}"#,
        )
        .await
        .unwrap();
        let voters = PollVoters {
            voters: [(43, "u43"), (44, "u44"), (45, "u45")]
                .into_iter()
                .map(|(id, username)| {
                    (
                        TelegramUserId(id),
                        Profile {
                            display_name: None,
                            username: Some(username.to_owned()),
                        },
                    )
                })
                .collect(),
            pages: 1,
        };
        // Le compte de la session (42) est l'opérateur : jamais listé comme destinataire.
        let gateway = Arc::new(
            FakeTelegramGateway::new()
                .with_self_id(TelegramUserId(42))
                .with_poll_voters(voters),
        );
        let service = self_service(&db, gateway.clone());
        let totals = crate::services::PollSyncService::new(
            db.pool.clone(),
            gateway,
            service.clock().clone(),
        )
        .sync_all()
        .await
        .unwrap();
        assert_eq!(totals.added, 3);

        let reply = service.status(TelegramUserId(42)).await.unwrap();
        assert!(
            reply.text.contains("Envois des utilisateurs (3) :"),
            "{}",
            reply.text
        );
        for username in ["@u43", "@u44", "@u45"] {
            assert!(
                reply.text.contains(&format!("{username} — EN_ATTENTE")),
                "{}",
                reply.text
            );
        }
        // Le compte de la session n'est jamais abonné ni désabonné par la synchro.
        let operator = repos::find_subscription(&db.pool, 42, "wf-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(operator.status, subscription::ACTIVE);
        db.cleanup().await;
    }

    #[tokio::test]
    async fn uncible_opts_out_and_cancels_active_deliveries() {
        let db = seed("uncible").await;
        let gateway = Arc::new(FakeTelegramGateway::new().with_poll(poll_snapshot()));
        let service = service(&db, gateway);

        let message = service
            .remove_from_reply(TelegramUserId(42), &context_with_option("MA=="))
            .await
            .unwrap();
        assert_eq!(message, "Rappel supprimé : Oui");

        let subscription = repos::find_subscription(&db.pool, 42, "wf-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(subscription.status, subscription::OPT_OUT);

        let active = repos::get_delivery(&db.pool, "del-active")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(active.status, delivery::CANCELLED);
        let done = repos::get_delivery(&db.pool, "del-done")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(done.status, delivery::DONE);
        let active_task = repos::get_execution_task(&db.pool, "task-active")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(active_task.status, task::CANCELLED);

        let user = repos::get_user(&db.pool, 42).await.unwrap().unwrap();
        assert!(user.current_reminder_ref.is_none());
        // Le déclencheur global n'est pas désactivé.
        let trigger = repos::get_trigger(&db.pool, "trig-1")
            .await
            .unwrap()
            .unwrap();
        assert!(trigger.is_active);
        db.cleanup().await;
    }

    #[tokio::test]
    async fn uncible_without_known_trigger_still_clears_pointer() {
        let db = seed("notrigger").await;
        // Autre option que celle du déclencheur seedé.
        let gateway = Arc::new(FakeTelegramGateway::new().with_poll(poll_snapshot()));
        let service = service(&db, gateway);
        let message = service
            .remove_from_reply(TelegramUserId(42), &context_with_option("MQ=="))
            .await
            .unwrap();
        assert_eq!(message, "Rappel supprimé : Non");
        // L'abonnement n'a pas été touché (pas de déclencheur correspondant).
        let subscription = repos::find_subscription(&db.pool, 42, "wf-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(subscription.status, subscription::ACTIVE);
        // Le pointeur pointait sur MA== : il reste inchangé.
        let user = repos::get_user(&db.pool, 42).await.unwrap().unwrap();
        assert_eq!(user.current_reminder_ref.as_deref(), Some("777:MA=="));
        db.cleanup().await;
    }
    async fn add_subscriber(
        db: &TestDb,
        user_id: i64,
        status: &str,
        created_at: TimestampMillis,
    ) -> String {
        let id = format!("sub-{user_id}");
        if repos::get_user(&db.pool, user_id).await.unwrap().is_none() {
            insert_user(&db.pool, user_id, created_at).await.unwrap();
        }
        insert_subscription(
            &db.pool,
            &SubscriptionRow {
                id: id.clone(),
                user_id,
                workflow_id: "wf-1".into(),
                status: status.into(),
                created_at,
            },
        )
        .await
        .unwrap();
        id
    }

    fn self_service(db: &TestDb, gateway: Arc<dyn TelegramGateway>) -> ReminderService {
        ReminderService::new(
            db.pool.clone(),
            gateway,
            Clock::fixed(TimestampMillis(1_792_710_317_916)),
            ScheduleClock::default(),
        )
    }

    #[tokio::test]
    async fn select_from_reply_creates_workflow_subscriber_and_pointer() {
        let db = TestDb::new().await;
        let gateway = Arc::new(
            FakeTelegramGateway::new()
                .with_poll(poll_snapshot())
                .with_profile(crate::domain::Profile {
                    display_name: Some("Alice".into()),
                    username: Some("alice".into()),
                }),
        );
        let service = self_service(&db, gateway);

        let message = service
            .select_from_reply(TelegramUserId(42), &context_with_option("MA=="))
            .await
            .unwrap();
        assert_eq!(message, "Rappel sélectionné : Oui");

        let trigger = repos::find_trigger(&db.pool, trigger_type::POLL_OPTION, "777:MA==")
            .await
            .unwrap()
            .unwrap();
        let workflow = repos::get_workflow(&db.pool, &trigger.workflow_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(workflow.nom, "Rappel - Oui");
        assert_eq!(trigger.status, OptionStatus::EnAttente.as_str());

        let steps = repos::list_steps_by_workflow(&db.pool, &workflow.id)
            .await
            .unwrap();
        assert_eq!(steps.len(), 1);
        let payload = WorkflowPayload::parse(&steps[0].config_payload).unwrap();
        assert_eq!(payload.chat_id.as_deref(), Some("-100123"));
        assert_eq!(payload.poll_message_id, Some(100));
        assert!(!payload.send);
        assert!(payload.text.is_empty());

        let user = repos::get_user(&db.pool, 42).await.unwrap().unwrap();
        assert_eq!(user.current_reminder_ref.as_deref(), Some("777:MA=="));
        assert_eq!(user.username.as_deref(), Some("alice"));
        assert_eq!(user.display_name.as_deref(), Some("Alice"));
        let subscription = repos::find_subscription(&db.pool, 42, &workflow.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(subscription.status, subscription::ACTIVE);

        // Une nouvelle sélection réutilise le workflow existant.
        service
            .select_from_reply(TelegramUserId(43), &context_with_option("MA=="))
            .await
            .unwrap();
        let triggers = repos::list_triggers_by_workflow(&db.pool, &workflow.id)
            .await
            .unwrap();
        assert_eq!(triggers.len(), 1);
        db.cleanup().await;
    }

    #[tokio::test]
    async fn list_marks_current_reminder_and_selects_by_index() {
        let db = TestDb::new().await;
        let gateway = Arc::new(FakeTelegramGateway::new());
        let service = self_service(&db, gateway);

        assert_eq!(
            service.list(TelegramUserId(42)).await.unwrap(),
            "Aucun rappel configuré."
        );

        let db = seed("list").await;
        // Réutilise le service construit ci-dessus avec la même base ? Non : nouvelle base.
        let db = {
            db.cleanup().await;
            seed("list2").await
        };
        let service = self_service(&db, Arc::new(FakeTelegramGateway::new()));
        assert_eq!(
            service.list(TelegramUserId(42)).await.unwrap(),
            "→ 1. Rappel - Oui list2"
        );
        assert_eq!(
            service.list(TelegramUserId(99)).await.unwrap(),
            "  1. Rappel - Oui list2"
        );

        assert_eq!(
            service
                .select_by_index(TelegramUserId(99), 1)
                .await
                .unwrap(),
            "Rappel courant : Rappel - Oui list2"
        );
        let user = repos::get_user(&db.pool, 99).await.unwrap().unwrap();
        assert_eq!(user.current_reminder_ref.as_deref(), Some("777:MA=="));

        assert!(matches!(
            service.select_by_index(TelegramUserId(99), 2).await,
            Err(CoreError::NotFound(message)) if message == "Aucun rappel à la position 2."
        ));
        assert!(matches!(
            service.select_by_index(TelegramUserId(99), 0).await,
            Err(CoreError::NotFound(message)) if message == "Aucun rappel à la position 0."
        ));
        db.cleanup().await;
    }

    #[tokio::test]
    async fn status_reports_no_reminder_then_full_context() {
        let db = TestDb::new().await;
        let service = self_service(&db, Arc::new(FakeTelegramGateway::new()));
        let reply = service.status(TelegramUserId(42)).await.unwrap();
        assert_eq!(reply.text, NO_CURRENT_REMINDER_TEXT);
        db.cleanup().await;

        let db = seed("status").await;
        let gateway = Arc::new(FakeTelegramGateway::new());
        let service = self_service(&db, gateway);
        service
            .configure_message(TelegramUserId(42), "Message   du\nrappel", None)
            .await
            .unwrap();

        let reply = service.status(TelegramUserId(42)).await.unwrap();
        assert!(
            reply
                .text
                .starts_with("Rappel courant : Rappel - Oui status")
        );
        assert!(reply.text.contains("État de l'option : EN_ATTENTE"));
        assert!(reply.text.contains("Option : 777:MA=="));
        assert!(reply.text.contains("Message : « Message du rappel »"));
        assert!(reply.text.contains("Envoi : désactivé"));
        assert!(!reply.text.contains("Prochain envoi : aucun"));
        assert!(reply.text.contains("Dernier envoi : DONE ("));
        assert!(reply.text.contains("Envois des utilisateurs (1) :"));
        assert!(reply.text.contains(
            "DONE: 1 · SCHEDULED: 0 · FAILED: 0 · EN_COURS: 0 · EN_ATTENTE: 0 · UNSUBSCRIBED: 0 · DONE_UNSUBSCRIBED: 0 · ANNULÉ: 0"
        ));
        assert!(reply.text.contains("#42 — DONE ("));
        let link = reply
            .entities
            .iter()
            .find(|entity| entity.string_field("url") == Some("tg://user?id=42"));
        assert!(link.is_some());
        db.cleanup().await;
    }

    #[tokio::test]
    async fn users_lists_subscribers_excluding_self() {
        let db = seed("users").await;
        let now = TimestampMillis::now();
        // Un abonné désinscrit avec un profil public.
        add_subscriber(&db, 77, subscription::OPT_OUT, now).await;
        repos::update_user_profile(&db.pool, 77, Some("bob"), Some("Bob"), now)
            .await
            .unwrap();
        repos::update_current_reminder_ref(&db.pool, 77, Some("777:MA=="), now)
            .await
            .unwrap();
        // Un utilisateur sans abonnement.
        insert_user(&db.pool, 55, now).await.unwrap();
        // Le compte de la session n'apparaît jamais.
        insert_user(&db.pool, 999, now).await.unwrap();

        let gateway = Arc::new(FakeTelegramGateway::new().with_self_id(TelegramUserId(999)));
        let service = self_service(&db, gateway);
        let reply = service.users(20).await.unwrap();
        assert!(reply.text.contains("#42 — Rappel - Oui users — DONE ("));
        assert!(reply.text.contains(" — Rappel - Oui users — UNSUBSCRIBED"));
        assert!(reply.text.contains("#55 — aucun rappel — aucun envoi"));
        assert!(reply.text.contains("@bob"));
        assert!(!reply.text.contains("#999"));
        assert!(
            reply
                .entities
                .iter()
                .any(|entity| entity.string_field("url") == Some("https://t.me/bob"))
        );
        db.cleanup().await;
    }

    #[tokio::test]
    async fn forget_cancels_active_deliveries_and_clears_pointer() {
        let db = seed("forget").await;
        let service = self_service(&db, Arc::new(FakeTelegramGateway::new()));
        let message = service.forget(TelegramUserId(42)).await.unwrap();
        assert_eq!(message, "Rappel oublié : Rappel - Oui forget");

        let delivery = repos::get_delivery(&db.pool, "del-active")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(delivery.status, delivery::CANCELLED);
        let task = repos::get_execution_task(&db.pool, "task-active")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(task.status, task::CANCELLED);
        let user = repos::get_user(&db.pool, 42).await.unwrap().unwrap();
        assert!(user.current_reminder_ref.is_none());

        assert_eq!(
            service.forget(TelegramUserId(42)).await.unwrap(),
            "Aucun rappel courant à oublier."
        );
        // Le déclencheur reste actif.
        let trigger = repos::get_trigger(&db.pool, "trig-1")
            .await
            .unwrap()
            .unwrap();
        assert!(trigger.is_active);
        db.cleanup().await;
    }

    #[tokio::test]
    async fn delete_removes_workflow_data_and_both_pointers() {
        let db = seed("delete").await;
        let now = TimestampMillis::now();
        // Un autre utilisateur pointe sur la même option via `current_poll_ref`.
        add_subscriber(&db, 99, subscription::ACTIVE, now).await;
        repos::update_current_poll_ref(&db.pool, 99, Some("777:MA=="), now)
            .await
            .unwrap();

        let service = self_service(&db, Arc::new(FakeTelegramGateway::new()));
        let message = service.delete(TelegramUserId(42)).await.unwrap();
        assert_eq!(
            message,
            "Rappel supprimé définitivement : Rappel - Oui delete"
        );

        assert!(
            repos::get_workflow(&db.pool, "wf-1")
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            repos::get_trigger(&db.pool, "trig-1")
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            repos::get_delivery(&db.pool, "del-active")
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            repos::list_subscriptions_by_workflow(&db.pool, "wf-1")
                .await
                .unwrap()
                .is_empty()
        );
        let user = repos::get_user(&db.pool, 42).await.unwrap().unwrap();
        assert!(user.current_reminder_ref.is_none());
        let other = repos::get_user(&db.pool, 99).await.unwrap().unwrap();
        assert!(other.current_poll_ref.is_none());
        db.cleanup().await;

        // Pointeur orphelin : le message le signale et efface le pointeur.
        let db = seed("orphan").await;
        repos::update_current_reminder_ref(&db.pool, 42, Some("1:MA=="), now)
            .await
            .unwrap();
        let service = self_service(&db, Arc::new(FakeTelegramGateway::new()));
        assert_eq!(
            service.delete(TelegramUserId(42)).await.unwrap(),
            "Le rappel courant n’existe plus."
        );
        let user = repos::get_user(&db.pool, 42).await.unwrap().unwrap();
        assert!(user.current_reminder_ref.is_none());
        db.cleanup().await;
    }

    #[tokio::test]
    async fn configure_message_stores_text_and_optional_entities() {
        let db = seed("configure").await;
        let service = self_service(&db, Arc::new(FakeTelegramGateway::new()));
        service
            .configure_message(
                TelegramUserId(42),
                "Bonjour",
                Some(vec![Entity::new("MessageEntityBold", 0, 7)]),
            )
            .await
            .unwrap();
        let step = repos::get_workflow_step(&db.pool, "step-1")
            .await
            .unwrap()
            .unwrap();
        let payload = WorkflowPayload::parse(&step.config_payload).unwrap();
        assert_eq!(payload.text, "Bonjour");
        assert_eq!(payload.entities.len(), 1);

        service
            .configure_message(TelegramUserId(42), "Salut", None)
            .await
            .unwrap();
        let step = repos::get_workflow_step(&db.pool, "step-1")
            .await
            .unwrap()
            .unwrap();
        assert!(!step.config_payload.contains("entities"));
        db.cleanup().await;
    }

    #[tokio::test]
    async fn send_creates_and_runs_deliveries_for_active_recipients() {
        let db = seed("send").await;
        let now = TimestampMillis::now();
        add_subscriber(&db, 43, subscription::ACTIVE, now).await;
        let gateway = Arc::new(FakeTelegramGateway::new());
        let service = self_service(&db, gateway.clone());

        assert!(matches!(
            service.send(TelegramUserId(42)).await,
            Err(CoreError::NotFound(message)) if message.contains("Définissez d’abord le message")
        ));

        service
            .configure_message(TelegramUserId(42), "Bonjour", None)
            .await
            .unwrap();
        let message = service.send(TelegramUserId(42)).await.unwrap();
        assert_eq!(message, "Rappel en cours d’envoi.");

        let sent = gateway.sent_messages();
        assert_eq!(sent.len(), 2);
        // Les anciens envois actifs sont annulés avant la nouvelle vague.
        let old = repos::get_delivery(&db.pool, "del-active")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(old.status, delivery::CANCELLED);

        let deliveries = repos::list_deliveries_by_trigger(&db.pool, "trig-1")
            .await
            .unwrap();
        let fresh: Vec<_> = deliveries
            .iter()
            .filter(|delivery| delivery.user_id == 43)
            .collect();
        assert_eq!(fresh.len(), 1);
        assert_eq!(fresh[0].status, delivery::DONE);
        assert_eq!(fresh[0].mode, delivery_mode::IMMEDIATE);

        let step = repos::get_workflow_step(&db.pool, "step-1")
            .await
            .unwrap()
            .unwrap();
        let payload = WorkflowPayload::parse(&step.config_payload).unwrap();
        assert!(payload.send);
        assert_eq!(payload.text, "Bonjour");
        assert!(payload.scheduled_for.is_none());
        assert!(payload.scheduled_message_id.is_none());

        let user = repos::get_user(&db.pool, 42).await.unwrap().unwrap();
        assert!(user.last_immediate_send_at.is_some());
        let trigger = repos::get_trigger(&db.pool, "trig-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(trigger.status, OptionStatus::EnCours.as_str());

        let cooldown = service.send(TelegramUserId(42)).await.unwrap();
        assert!(cooldown.starts_with("Anti-spam : patientez encore "));
        db.cleanup().await;
    }

    #[tokio::test]
    async fn send_never_downgrades_a_closed_option() {
        let db = seed("closed").await;
        let now = TimestampMillis::now();
        add_subscriber(&db, 43, subscription::ACTIVE, now).await;
        repos::update_trigger_status(&db.pool, "trig-1", OptionStatus::Ferme.as_str())
            .await
            .unwrap();
        let service = self_service(&db, Arc::new(FakeTelegramGateway::new()));
        service
            .configure_message(TelegramUserId(42), "Bonjour", None)
            .await
            .unwrap();
        service.send(TelegramUserId(42)).await.unwrap();
        let trigger = repos::get_trigger(&db.pool, "trig-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(trigger.status, OptionStatus::Ferme.as_str());
        db.cleanup().await;
    }

    #[tokio::test]
    async fn plan_validates_delay_and_schedules_deliveries() {
        let db = seed("plan").await;
        let service = self_service(&db, Arc::new(FakeTelegramGateway::new()));
        let now = service.clock().now();
        add_subscriber(&db, 43, subscription::ACTIVE, now).await;

        assert!(matches!(
            service.plan(TelegramUserId(42), TimestampMillis(now.0 + 3_600_000)).await,
            Err(CoreError::NotFound(message)) if message.contains("Définissez d’abord le message")
        ));

        service
            .configure_message(TelegramUserId(42), "Bonjour", None)
            .await
            .unwrap();
        assert!(matches!(
            service.plan(TelegramUserId(42), TimestampMillis(now.0 + 30_000)).await,
            Err(CoreError::NotFound(message)) if message.contains("au moins 1 minute")
        ));

        let run_at = TimestampMillis(now.0 + 3_600_000);
        let message = service.plan(TelegramUserId(42), run_at).await.unwrap();
        assert_eq!(
            message,
            format!(
                "Rappel planifié pour 2 destinataire(s) {}.",
                ScheduleClock::default().describe(run_at)
            )
        );

        let deliveries = repos::list_deliveries_by_trigger(&db.pool, "trig-1")
            .await
            .unwrap();
        let scheduled: Vec<_> = deliveries
            .iter()
            .filter(|delivery| delivery.status == delivery::SCHEDULED)
            .collect();
        assert_eq!(scheduled.len(), 2);
        assert!(
            scheduled
                .iter()
                .all(|delivery| delivery.mode == delivery_mode::SCHEDULED)
        );
        assert!(
            scheduled
                .iter()
                .all(|delivery| delivery.scheduled_for == Some(run_at))
        );

        let tasks = repos::list_due_execution_tasks(&db.pool, TimestampMillis(i64::MAX), 50)
            .await
            .unwrap();
        assert!(tasks.iter().all(|task| task.run_at == run_at));

        let step = repos::get_workflow_step(&db.pool, "step-1")
            .await
            .unwrap()
            .unwrap();
        let payload = WorkflowPayload::parse(&step.config_payload).unwrap();
        assert!(payload.send);
        assert_eq!(
            payload.scheduled_for.as_deref(),
            Some(run_at.to_rfc3339().as_str())
        );
        let trigger = repos::get_trigger(&db.pool, "trig-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(trigger.status, OptionStatus::Scheduled.as_str());
        db.cleanup().await;
    }

    #[tokio::test]
    async fn set_option_status_updates_trigger_and_notifies_pending() {
        let db = seed("set").await;
        let now = TimestampMillis::now();
        add_subscriber(&db, 43, subscription::ACTIVE, now).await;
        let gateway = Arc::new(FakeTelegramGateway::new());
        let service = self_service(&db, gateway.clone());
        service
            .configure_message(TelegramUserId(42), "Bonjour", None)
            .await
            .unwrap();

        let unknown = service
            .set_option_status(TelegramUserId(42), "bizarre")
            .await
            .unwrap();
        assert_eq!(
            unknown,
            "État inconnu : bizarre\nValeurs acceptées : EN_ATTENTE, SCHEDULED, EN_COURS, FERME"
        );

        let message = service
            .set_option_status(TelegramUserId(42), "en_cours")
            .await
            .unwrap();
        assert_eq!(
            message,
            "État de l'option : EN_ATTENTE → EN_COURS\nRappel courant : Rappel - Oui set\nEn attente prévenu(s) : 1/1."
        );
        let sent = gateway.sent_messages();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].chat_id, ChatId(43));
        assert_eq!(sent[0].text, "Bonjour");

        let trigger = repos::get_trigger(&db.pool, "trig-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(trigger.status, OptionStatus::EnCours.as_str());

        // Même état : pas de nouvelle notification.
        let again = service
            .set_option_status(TelegramUserId(42), "EN_COURS")
            .await
            .unwrap();
        assert_eq!(
            again,
            "État de l'option : EN_COURS → EN_COURS\nRappel courant : Rappel - Oui set"
        );
        assert_eq!(gateway.sent_messages().len(), 1);
        db.cleanup().await;
    }

    #[test]
    fn reply_text_entities_slices_the_stored_suffix() {
        let full = ".rappel msg Bonjour";
        let entities = vec![Entity::new("MessageEntityBold", 12, 7)];
        let sliced = reply_text_entities(full, "Bonjour", &entities).unwrap();
        assert_eq!(sliced.len(), 1);
        assert_eq!(sliced[0].offset, 0);
        assert_eq!(sliced[0].length, 7);
        assert!(reply_text_entities(full, "", &entities).is_none());
        assert!(reply_text_entities(full, "Bonjour", &[]).is_none());
    }

    #[test]
    fn preview_text_formats_and_truncates() {
        assert_eq!(preview_text(""), "non défini");
        assert_eq!(preview_text("   "), "non défini");
        assert_eq!(preview_text("Bonjour\n le monde"), "« Bonjour le monde »");
        let long = "x".repeat(PREVIEW_MAX_LENGTH + 1);
        let preview = preview_text(&long);
        assert!(preview.starts_with("« "));
        assert!(preview.ends_with("… »"));
        assert_eq!(
            crate::telegram::utf16::utf16_len(&preview),
            PREVIEW_MAX_LENGTH + 4
        );
    }
    #[tokio::test]
    async fn send_and_plan_cancel_each_other_and_cooldown_bounds() {
        let db = seed("interplay").await;
        let service = self_service(&db, Arc::new(FakeTelegramGateway::new()));
        let now = service.clock().now();
        add_subscriber(&db, 43, subscription::ACTIVE, now).await;
        service
            .configure_message(TelegramUserId(42), "Bonjour", None)
            .await
            .unwrap();

        // Planification : deux envois SCHEDULED et leurs tâches.
        let run_at = TimestampMillis(now.0 + 3_600_000);
        service.plan(TelegramUserId(42), run_at).await.unwrap();
        let scheduled: Vec<_> = repos::list_deliveries_by_trigger(&db.pool, "trig-1")
            .await
            .unwrap()
            .into_iter()
            .filter(|delivery| delivery.status == delivery::SCHEDULED)
            .collect();
        assert_eq!(scheduled.len(), 2);

        // Envoi immédiat : les envois planifiés sont annulés, pas les terminés.
        service.send(TelegramUserId(42)).await.unwrap();
        let deliveries = repos::list_deliveries_by_trigger(&db.pool, "trig-1")
            .await
            .unwrap();
        let cancelled = deliveries
            .iter()
            .filter(|delivery| delivery.status == delivery::CANCELLED)
            .count();
        let done = deliveries
            .iter()
            .filter(|delivery| delivery.status == delivery::DONE)
            .count();
        // L'envoi actif du seed (annulé par `plan`) + les deux envois planifiés.
        assert_eq!(cancelled, 3);
        // Les deux envois immédiats + l'ancien envoi `del-done` du seed.
        assert_eq!(done, 3);

        // Replanification : les envois DONE ne sont pas touchés.
        service
            .plan(TelegramUserId(42), TimestampMillis(now.0 + 7_200_000))
            .await
            .unwrap();
        let deliveries = repos::list_deliveries_by_trigger(&db.pool, "trig-1")
            .await
            .unwrap();
        assert_eq!(
            deliveries
                .iter()
                .filter(|delivery| delivery.status == delivery::SCHEDULED)
                .count(),
            2
        );
        assert_eq!(
            deliveries
                .iter()
                .filter(|delivery| delivery.status == delivery::DONE)
                .count(),
            3
        );

        // Bornes du cooldown anti-spam (5 s).
        let cooldown = service.send(TelegramUserId(42)).await.unwrap();
        assert_eq!(
            cooldown,
            "Anti-spam : patientez encore 5 s avant un nouvel envoi."
        );
        service.clock().set(TimestampMillis(now.0 + 4_999));
        let cooldown = service.send(TelegramUserId(42)).await.unwrap();
        assert_eq!(
            cooldown,
            "Anti-spam : patientez encore 1 s avant un nouvel envoi."
        );
        service.clock().set(TimestampMillis(now.0 + 5_000));
        assert_eq!(
            service.send(TelegramUserId(42)).await.unwrap(),
            "Rappel en cours d’envoi."
        );
        db.cleanup().await;
    }

    #[tokio::test]
    async fn plan_never_downgrades_a_closed_option() {
        let db = seed("closedplan").await;
        let service = self_service(&db, Arc::new(FakeTelegramGateway::new()));
        let now = service.clock().now();
        add_subscriber(&db, 43, subscription::ACTIVE, now).await;
        repos::update_trigger_status(&db.pool, "trig-1", OptionStatus::Ferme.as_str())
            .await
            .unwrap();
        service
            .configure_message(TelegramUserId(42), "Bonjour", None)
            .await
            .unwrap();
        service
            .plan(TelegramUserId(42), TimestampMillis(now.0 + 3_600_000))
            .await
            .unwrap();
        let trigger = repos::get_trigger(&db.pool, "trig-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(trigger.status, OptionStatus::Ferme.as_str());
        db.cleanup().await;
    }
}
