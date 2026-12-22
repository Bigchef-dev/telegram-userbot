import { Injectable, Logger, NotFoundException } from '@nestjs/common';
import type { Delivery } from '@prisma/client';
import { Prisma } from '@prisma/client';
import { Api } from 'teleproto';
import type { NewMessageEvent } from 'teleproto/events';
import { PrismaService } from '../prisma/prisma.service';
import { ExecutionService } from '../queue/execution.service';
import { PollAudienceService, type Recipient } from '../poll/poll-audience.service';
import {
  OPTION_STATUS,
  optionStatusLabel,
  parseOptionStatus,
} from '../option/option-status';
import { TextBuilder, type CommandReply } from '../command/command.reply';
import { type StoredEntity } from '../command/entity.util';
import { TelegramClientService } from '../telegram/telegram-client.service';
import { buildDeliveryOperations } from '../delivery/delivery-operations';
import { resolveProfiles, userLabel, userLink } from '../command/user-format';
import {
  ACTIVE_DELIVERY_STATUSES,
  DELIVERY_MODE,
  DELIVERY_STATUS,
  SUBSCRIPTION_STATUS,
  TERMINAL_DELIVERY_STATUSES,
  deliveryDisplayDate,
  deliveryStatusLabel,
  type DeliveryStatusLabel,
} from '../delivery/delivery.constants';

interface ReminderTarget {
  extRef: string;
  optionText: string;
  chatId: string;
  pollMessageId: number;
}

interface ReminderPayload {
  send: boolean;
  text: string;
  replyToOption: true;
  entities?: StoredEntity[];
  chatId?: string;
  pollMessageId?: number;
  scheduledMessageId?: number;
  scheduledFor?: string;
}

const TRIGGER_TYPE = 'POLL_OPTION';
const ACTION_TYPE = 'SEND_MESSAGE';
const IMMEDIATE_COOLDOWN_MS = 5_000;
const OVERVIEW_USER_LIMIT = 30;

@Injectable()
export class ReminderService {
  private readonly logger = new Logger(ReminderService.name);

  constructor(
    private readonly prisma: PrismaService,
    private readonly telegram: TelegramClientService,
    private readonly audience: PollAudienceService,
    private readonly execution: ExecutionService,
  ) {}

  async selectFromReply(userId: bigint, event?: NewMessageEvent): Promise<string> {
    const target = await this.resolveFromReply(event);
    const workflow = await this.upsertWorkflow(target);
    const profile = await this.telegram.getProfile(userId).catch(() => null);

    await this.audience.ensureSubscriber(userId, workflow.id, {
      currentReminderRef: target.extRef,
      displayName: profile?.displayName ?? null,
      username: profile?.username ?? null,
    });
    this.logger.log(
      {
        event: 'reminder.selected',
        userId: userId.toString(),
        workflowId: workflow.id,
        extRef: target.extRef,
      },
      ReminderService.name,
    );

    return `Rappel sélectionné : ${target.optionText}`;
  }

  async list(userId: bigint): Promise<string> {
    const reminders = await this.activeReminders();
    if (reminders.length === 0) return 'Aucun rappel configuré.';

    const current = await this.currentRef(userId);
    return reminders
      .map((reminder, index) => {
        const marker = reminder.extRef === current ? '→' : ' ';
        return `${marker} ${index + 1}. ${reminder.workflow.nom}`;
      })
      .join('\n');
  }

  async selectByIndex(userId: bigint, index: number): Promise<string> {
    const reminders = await this.activeReminders();
    const reminder = reminders[index - 1];
    if (!reminder) throw new NotFoundException(`Aucun rappel à la position ${index}.`);

    await this.audience.ensureSubscriber(userId, reminder.workflowId, {
      currentReminderRef: reminder.extRef,
    });
    return `Rappel courant : ${reminder.workflow.nom}`;
  }

  async setOptionStatus(userId: bigint, input: string): Promise<string> {
    const status = parseOptionStatus(input);
    if (!status) {
      return [
        `État inconnu : ${input}`,
        `Valeurs acceptées : ${['EN_ATTENTE', 'SCHEDULED', 'EN_COURS', 'FERME'].join(', ')}`,
      ].join('\n');
    }

    const context = await this.currentContext(userId);
    const previous = optionStatusLabel(context.trigger.status);

    await this.prisma.trigger.update({
      where: { id: context.trigger.id },
      data: { status },
    });

    this.logger.log(
      {
        event: 'option.status_changed',
        userId: userId.toString(),
        triggerId: context.trigger.id,
        previous,
        status,
      },
      ReminderService.name,
    );

    const lines = [
      `État de l'option : ${previous} → ${status}`,
      `Rappel courant : ${context.trigger.workflow.nom}`,
    ];

    if (status === OPTION_STATUS.EN_COURS && previous !== OPTION_STATUS.EN_COURS) {
      lines.push(await this.notifyPendingRecipients(context.trigger));
    }

    return lines.join('\n');
  }

  /**
   * Prévient les destinataires qui n'ont encore reçu aucun envoi pour cette option.
   */
  private async notifyPendingRecipients(trigger: {
    id: string;
    workflowId: string;
  }): Promise<string> {
    const { payload } = await this.currentContextPayload(trigger.workflowId);
    const recipients = await this.audience.activeRecipients(trigger.workflowId);
    if (recipients.length === 0) return 'Aucun destinataire à prévenir.';

    const delivered = await this.prisma.delivery.findMany({
      where: {
        triggerId: trigger.id,
        subscriptionId: { in: recipients.map((recipient) => recipient.subscriptionId) },
      },
      select: { subscriptionId: true },
    });
    const deliveredIds = new Set(delivered.map((delivery) => delivery.subscriptionId));

    const pending = recipients.filter(
      (recipient) => !deliveredIds.has(recipient.subscriptionId),
    );
    if (pending.length === 0) return 'Tous les destinataires ont déjà été contactés.';

    const text =
      payload?.text?.trim() ||
      'Le rappel est en cours de préparation : vous êtes en attente.';

    let sent = 0;
    for (const recipient of pending) {
      try {
        await this.telegram.sendMessage(recipient.userId.toString(), text);
        sent += 1;
      } catch (error) {
        this.logger.warn(
          {
            event: 'option.pending_notice_failed',
            userId: recipient.userId.toString(),
            triggerId: trigger.id,
            err: error,
          },
          ReminderService.name,
        );
      }
    }

    return `En attente prévenu(s) : ${sent}/${pending.length}.`;
  }

  private async currentContextPayload(workflowId: string): Promise<{
    payload: ReminderPayload | null;
    stepId: string | null;
  }> {
    const step = await this.prisma.workflowStep.findFirst({
      where: { workflowId, actionType: ACTION_TYPE },
      orderBy: { stepOrder: 'asc' },
    });
    if (!step) return { payload: null, stepId: null };
    return { payload: this.payloadOf(step), stepId: step.id };
  }

  async status(userId: bigint): Promise<CommandReply> {
    const ref = await this.currentRef(userId);
    if (!ref) {
      return {
        text: 'Aucun rappel courant. Répondez à une option avec .rappel ou utilisez .rappel list.',
      };
    }

    const context = await this.currentContext(userId);
    const upcoming = await this.prisma.delivery.findFirst({
      where: {
        triggerId: context.trigger.id,
        status: { in: ACTIVE_DELIVERY_STATUSES },
      },
      orderBy: { createdAt: 'desc' },
    });
    const last = await this.prisma.delivery.findFirst({
      where: {
        triggerId: context.trigger.id,
        status: { in: TERMINAL_DELIVERY_STATUSES },
      },
      orderBy: { updatedAt: 'desc' },
    });

    const builder = new TextBuilder()
      .line(`Rappel courant : ${context.trigger.workflow.nom}`)
      .line(`État de l'option : ${optionStatusLabel(context.trigger.status)}`)
      .line(`Option : ${context.trigger.extRef}`)
      .line(`Message : ${this.previewText(context.payload.text)}`)
      .line(`Envoi : ${context.payload.send ? 'activé' : 'désactivé'}`)
      .line(
        `Prochain envoi : ${
          upcoming
            ? this.formatDate(deliveryDisplayDate(upcoming) ?? upcoming.createdAt)
            : 'aucun'
        }`,
      )
      .line(
        `Dernier envoi : ${
          last
            ? `${deliveryStatusLabel(last.status)} (${this.formatDate(
                deliveryDisplayDate(last) ?? last.updatedAt,
              )})`
            : 'aucun'
        }`,
      )
      .line();

    return builder.append(await this.deliveryOverview(context.trigger)).build();
  }

  async users(limit = 20): Promise<CommandReply> {
    const selfId = await this.telegram.getSelfId();
    const users = await this.prisma.user.findMany({
      include: {
        subscriptions: {
          include: {
            workflow: { include: { triggers: true } },
            deliveries: { orderBy: { createdAt: 'desc' }, take: 1 },
          },
          orderBy: { createdAt: 'asc' },
        },
      },
      orderBy: { idTelegram: 'asc' },
      take: limit,
    });
    const visibleUsers = users.filter((user) => selfId !== user.idTelegram.toString());
    if (visibleUsers.length === 0) return { text: 'Aucun utilisateur enregistré.' };

    const rows = visibleUsers
      .map((user) => {
        const subscription = user.subscriptions.find((candidate) =>
          candidate.workflow.triggers.some((trigger) => trigger.extRef === user.currentReminderRef),
        );
        return { user, subscription };
      })
      .sort((a, b) => {
        const aDate = a.subscription?.createdAt ?? a.user.createdAt;
        const bDate = b.subscription?.createdAt ?? b.user.createdAt;
        return (aDate?.getTime() ?? 0) - (bDate?.getTime() ?? 0);
      });

    const builder = new TextBuilder();
    for (const { user, subscription } of rows) {
      const reminder = subscription?.workflow.nom ?? 'aucun rappel';
      const delivery = subscription?.deliveries[0] ?? null;
      const label = subscription ? this.userStatusLabel(subscription.status, delivery) : null;
      const deliveryText = subscription
        ? delivery
          ? `${label} (${this.formatDate(deliveryDisplayDate(delivery) ?? delivery.updatedAt)})`
          : label === 'EN_ATTENTE'
            ? 'aucun envoi'
            : label
        : 'aucun envoi';

      builder
        .pushLabel(userLabel(user, user.idTelegram), userLink(user))
        .line(` — ${reminder} — ${deliveryText}`);
    }
    return builder.build();
  }

  async forget(userId: bigint): Promise<string> {
    const ref = await this.currentRef(userId);
    if (!ref) return 'Aucun rappel courant à oublier.';

    const context = await this.currentContext(userId);
    await this.audience.cancelWorkflowActive(
      context.trigger.workflowId,
      DELIVERY_STATUS.CANCELLED,
    );

    await this.prisma.user.update({
      where: { idTelegram: userId },
      data: { currentReminderRef: null },
    });
    this.logger.log(
      { event: 'reminder.forgotten', userId: userId.toString(), extRef: ref },
      ReminderService.name,
    );
    return `Rappel oublié : ${context.trigger.workflow.nom}`;
  }

  async delete(userId: bigint): Promise<string> {
    const ref = await this.currentRef(userId);
    if (!ref) return 'Aucun rappel courant à supprimer.';

    const trigger = await this.prisma.trigger.findUnique({
      where: { triggerType_extRef: { triggerType: TRIGGER_TYPE, extRef: ref } },
      include: { workflow: true },
    });
    if (!trigger) {
      await this.prisma.user.update({
        where: { idTelegram: userId },
        data: { currentReminderRef: null },
      });
      return 'Le rappel courant n’existe plus.';
    }

    await this.audience.deleteWorkflowData(trigger.workflowId, ref);
    this.logger.log(
      {
        event: 'reminder.deleted',
        userId: userId.toString(),
        workflowId: trigger.workflowId,
        extRef: ref,
      },
      ReminderService.name,
    );

    return `Rappel supprimé définitivement : ${trigger.workflow.nom}`;
  }

  async removeFromReply(userId: bigint, event?: NewMessageEvent): Promise<string> {
    const target = await this.resolveFromReply(event);
    const trigger = await this.prisma.trigger.findUnique({
      where: { triggerType_extRef: { triggerType: TRIGGER_TYPE, extRef: target.extRef } },
    });

    if (trigger) {
      await this.audience.markOptOut(userId, trigger.workflowId);
      this.logger.log(
        {
          event: 'reminder.opt_out',
          userId: userId.toString(),
          workflowId: trigger.workflowId,
          extRef: target.extRef,
        },
        ReminderService.name,
      );
    }

    const user = await this.prisma.user.findUnique({ where: { idTelegram: userId } });
    if (user?.currentReminderRef === target.extRef) {
      await this.prisma.user.update({
        where: { idTelegram: userId },
        data: { currentReminderRef: null },
      });
    }
    return `Rappel supprimé : ${target.optionText}`;
  }

  async configureMessage(
    userId: bigint,
    text: string,
    entities?: StoredEntity[],
  ): Promise<void> {
    const { step, payload } = await this.currentContext(userId);
    const nextPayload = { ...payload, text };
    if (entities && entities.length > 0) nextPayload.entities = entities;
    else delete nextPayload.entities;

    await this.prisma.workflowStep.update({
      where: { id: step.id },
      data: { configPayload: nextPayload as Prisma.InputJsonValue },
    });
  }

  async send(userId: bigint): Promise<string> {
    const remaining = await this.remainingCooldownSeconds(userId);
    if (remaining > 0) {
      return `Anti-spam : patientez encore ${remaining} s avant un nouvel envoi.`;
    }

    const { trigger, step, payload } = await this.currentContext(userId);
    if (!payload.text) {
      throw new NotFoundException('Définissez d’abord le message avec .rappel msg <message>.');
    }

    const recipients = await this.audience.activeRecipients(trigger.workflowId);
    if (recipients.length === 0) return 'Aucun destinataire pour ce rappel.';

    await this.audience.cancelWorkflowActive(
      trigger.workflowId,
      DELIVERY_STATUS.CANCELLED,
    );

    const nextPayload = { ...payload, send: true };
    delete nextPayload.scheduledMessageId;
    delete nextPayload.scheduledFor;

    const now = new Date();
    const { taskIds, operations } = this.buildDeliveryOperations(
      recipients,
      trigger,
      step,
      now,
      DELIVERY_MODE.IMMEDIATE,
      DELIVERY_STATUS.PENDING,
    );

    await this.prisma.$transaction([
      ...operations,
      this.prisma.workflowStep.update({
        where: { id: step.id },
        data: { configPayload: nextPayload as Prisma.InputJsonValue },
      }),
      this.prisma.user.update({
        where: { idTelegram: userId },
        data: { lastImmediateSendAt: now },
      }),
    ]);

    this.logger.log(
      {
        event: 'reminder.send_requested',
        userId: userId.toString(),
        workflowId: trigger.workflowId,
        recipients: recipients.length,
      },
      ReminderService.name,
    );

    for (const taskId of taskIds) {
      await this.execution.execute(taskId);
    }
    return 'Rappel en cours d’envoi.';
  }

  async plan(userId: bigint, runAt: Date): Promise<string> {
    if (runAt.getTime() < Date.now() + 60_000) {
      throw new NotFoundException(
        'La date de planification doit être au moins 1 minute dans le futur.',
      );
    }

    const { trigger, step, payload } = await this.currentContext(userId);
    if (!payload.text) {
      throw new NotFoundException('Définissez d’abord le message avec .rappel msg <message>.');
    }

    const recipients = await this.audience.activeRecipients(trigger.workflowId);
    if (recipients.length === 0) return 'Aucun destinataire pour ce rappel.';

    await this.audience.cancelWorkflowActive(
      trigger.workflowId,
      DELIVERY_STATUS.CANCELLED,
    );

    const nextPayload = { ...payload, send: true, scheduledFor: runAt.toISOString() };
    delete nextPayload.scheduledMessageId;

    const { operations } = this.buildDeliveryOperations(
      recipients,
      trigger,
      step,
      runAt,
      DELIVERY_MODE.SCHEDULED,
      DELIVERY_STATUS.SCHEDULED,
    );

    await this.prisma.$transaction([
      ...operations,
      this.prisma.workflowStep.update({
        where: { id: step.id },
        data: { configPayload: nextPayload as Prisma.InputJsonValue },
      }),
    ]);

    this.logger.log(
      {
        event: 'reminder.scheduled',
        userId: userId.toString(),
        workflowId: trigger.workflowId,
        recipients: recipients.length,
        runAt: runAt.toISOString(),
      },
      ReminderService.name,
    );
    return `Rappel planifié pour ${recipients.length} destinataire(s) à ${runAt.toISOString()}.`;
  }

  private buildDeliveryOperations(
    recipients: Recipient[],
    trigger: { id: string },
    step: { id: string },
    runAt: Date,
    mode: string,
    deliveryStatus: string,
  ): { taskIds: string[]; operations: Prisma.PrismaPromise<unknown>[] } {
    return buildDeliveryOperations(this.prisma, {
      recipients,
      triggerId: trigger.id,
      stepId: step.id,
      runAt,
      mode,
      deliveryStatus,
    });
  }

  private async remainingCooldownSeconds(userId: bigint): Promise<number> {
    const user = await this.prisma.user.findUnique({ where: { idTelegram: userId } });
    if (!user?.lastImmediateSendAt) return 0;

    const elapsed = Date.now() - user.lastImmediateSendAt.getTime();
    return elapsed >= IMMEDIATE_COOLDOWN_MS
      ? 0
      : Math.ceil((IMMEDIATE_COOLDOWN_MS - elapsed) / 1000);
  }

  private async currentContext(userId: bigint) {
    const ref = await this.currentRef(userId);
    if (!ref) {
      throw new NotFoundException(
        'Aucun rappel courant. Répondez à une option avec .rappel ou utilisez .rappel list.',
      );
    }

    const trigger = await this.prisma.trigger.findFirst({
      where: { extRef: ref, triggerType: TRIGGER_TYPE, isActive: true },
      include: { workflow: true },
    });
    if (!trigger) {
      throw new NotFoundException('Le rappel courant n’existe plus. Utilisez .rappel list.');
    }

    const step = await this.prisma.workflowStep.findFirstOrThrow({
      where: { workflowId: trigger.workflowId, actionType: ACTION_TYPE },
      orderBy: { stepOrder: 'asc' },
    });
    const subscription = await this.prisma.subscription.findUnique({
      where: { userId_workflowId: { userId, workflowId: trigger.workflowId } },
    });
    if (!subscription) {
      throw new NotFoundException('Rappel non sélectionné : répondez à l’option avec .rappel.');
    }

    return { trigger, step, subscription, payload: this.payloadOf(step) };
  }

  private async deliveryOverview(trigger: {
    id: string;
    workflowId: string;
  }): Promise<CommandReply> {
    const selfId = await this.telegram.getSelfId();
    const subscriptions = await this.prisma.subscription.findMany({
      where: {
        workflowId: trigger.workflowId,
        status: {
          in: [
            SUBSCRIPTION_STATUS.ACTIVE,
            SUBSCRIPTION_STATUS.OPT_OUT,
            SUBSCRIPTION_STATUS.UNSUBSCRIBED,
          ],
        },
      },
      include: {
        user: true,
        deliveries: { orderBy: { createdAt: 'desc' }, take: 1 },
      },
      orderBy: { createdAt: 'asc' },
    });
    const recipients = subscriptions
      .filter((subscription) => selfId !== subscription.userId.toString())
      .sort((a, b) => (a.createdAt?.getTime() ?? 0) - (b.createdAt?.getTime() ?? 0));
    if (recipients.length === 0) {
      return { text: 'Envois des utilisateurs (0) : aucun destinataire.' };
    }

    const rows = recipients.map((subscription) => {
      const delivery = subscription.deliveries[0] ?? null;
      return {
        subscription,
        delivery,
        label: this.userStatusLabel(subscription.status, delivery),
      };
    });
    const profiles = await resolveProfiles(this.telegram, this.prisma, recipients);

    const counts = new Map<string, number>();
    for (const row of rows) counts.set(row.label, (counts.get(row.label) ?? 0) + 1);
    const summary = (
      [
        'DONE',
        'SCHEDULED',
        'FAILED',
        'EN_COURS',
        'EN_ATTENTE',
        'UNSUBSCRIBED',
        'DONE_UNSUBSCRIBED',
        'ANNULÉ',
      ] as const
    )
      .map((label) => `${label}: ${counts.get(label) ?? 0}`)
      .join(' · ');

    const builder = new TextBuilder()
      .line(`Envois des utilisateurs (${rows.length}) :`)
      .line(summary);

    rows.slice(0, OVERVIEW_USER_LIMIT).forEach(({ delivery, label }, index) => {
      const profile = profiles[index];
      const date = delivery ? deliveryDisplayDate(delivery) : null;

      builder
        .pushLabel(profile.name, userLink(profile, profile.userId))
        .line(` — ${label}${date ? ` (${this.formatDate(date)})` : ''}`);
    });
    if (rows.length > OVERVIEW_USER_LIMIT) {
      builder.line(`… et ${rows.length - OVERVIEW_USER_LIMIT} autre(s).`);
    }

    return builder.build();
  }

  private previewText(text?: string | null): string {
    if (!text) return 'non défini';
    const single = text.replace(/\s+/g, ' ').trim();
    const max = 120;
    return `« ${single.length > max ? `${single.slice(0, max - 1)}…` : single} »`;
  }

  private formatDate(date: Date): string {
    return date.toISOString();
  }

  private userStatusLabel(subscriptionStatus: string, delivery: Delivery | null): DeliveryStatusLabel {
    const unsubscribed =
      subscriptionStatus === SUBSCRIPTION_STATUS.UNSUBSCRIBED ||
      subscriptionStatus === SUBSCRIPTION_STATUS.OPT_OUT;
    if (unsubscribed) {
      if (
        delivery?.status === DELIVERY_STATUS.DONE ||
        delivery?.status === DELIVERY_STATUS.DONE_UNSUBSCRIBED
      ) {
        return 'DONE_UNSUBSCRIBED';
      }
      return 'UNSUBSCRIBED';
    }
    if (
      delivery &&
      delivery.status !== DELIVERY_STATUS.UNSUBSCRIBED &&
      delivery.status !== DELIVERY_STATUS.DONE_UNSUBSCRIBED
    ) {
      return deliveryStatusLabel(delivery.status);
    }
    return 'EN_ATTENTE';
  }

  private async upsertWorkflow(target: ReminderTarget): Promise<{ id: string }> {
    const existing = await this.prisma.trigger.findUnique({
      where: { triggerType_extRef: { triggerType: TRIGGER_TYPE, extRef: target.extRef } },
    });
    if (existing) {
      if (!existing.isActive) {
        await this.prisma.trigger.update({ where: { id: existing.id }, data: { isActive: true } });
      }
      return { id: existing.workflowId };
    }

    const payload: ReminderPayload = {
      send: false,
      text: '',
      replyToOption: true,
      chatId: target.chatId,
      pollMessageId: target.pollMessageId,
    };

    return this.prisma.workflow.create({
      data: {
        nom: `Rappel - ${target.optionText}`,
        triggers: { create: { triggerType: TRIGGER_TYPE, extRef: target.extRef } },
        steps: {
          create: {
            stepOrder: 1,
            actionType: ACTION_TYPE,
            configPayload: payload as unknown as Prisma.InputJsonValue,
          },
        },
      },
    });
  }

  private async activeReminders() {
    return this.prisma.trigger.findMany({
      where: { triggerType: TRIGGER_TYPE, isActive: true },
      include: { workflow: true },
      orderBy: { workflow: { nom: 'asc' } },
    });
  }

  private payloadOf(step: { configPayload: unknown }): ReminderPayload {
    const payload = step.configPayload as Partial<ReminderPayload> | null;
    return { send: false, text: '', replyToOption: true, ...payload };
  }

  private async currentRef(userId: bigint): Promise<string | null> {
    const user = await this.prisma.user.findUnique({ where: { idTelegram: userId } });
    return user?.currentReminderRef ?? null;
  }

  private async resolveFromReply(event?: NewMessageEvent): Promise<ReminderTarget> {
    const message = event?.message;
    const pollOption = message?.replyTo?.pollOption;
    if (!message || !pollOption) {
      throw new NotFoundException('Répondez à une option de sondage avec .rappel.');
    }

    const pollMessage = await message.getReplyMessage();
    if (!pollMessage || !(pollMessage.media instanceof Api.MessageMediaPoll)) {
      throw new NotFoundException('Le message parent n’est pas un sondage.');
    }

    const media = pollMessage.media;
    const answers = media.poll.answers as Api.PollAnswer[];
    const selected = answers.find((answer) =>
      Buffer.from(answer.option).equals(Buffer.from(pollOption)),
    );
    if (!selected) throw new NotFoundException('Option de sondage introuvable.');

    const chatId = message.chatId;
    if (chatId === undefined) throw new NotFoundException('Chat de la commande introuvable.');

    return {
      extRef: `${media.poll.id.toString()}:${Buffer.from(selected.option).toString('base64')}`,
      optionText: selected.text.text,
      chatId: chatId.toString(),
      pollMessageId: pollMessage.id,
    };
  }
}
