import { mkdir, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { Injectable, Logger, NotFoundException } from '@nestjs/common';
import type { Delivery } from '@prisma/client';
import { Prisma } from '@prisma/client';
import { Api } from 'teleproto';
import type { NewMessageEvent } from 'teleproto/events';
import { PrismaService } from '../prisma/prisma.service';
import { TelegramClientService } from '../telegram/telegram-client.service';
import { PollAudienceService, type Recipient } from './poll-audience.service';
import { buildDeliveryOperations } from '../delivery/delivery-operations';
import {
  ACTIVE_DELIVERY_STATUSES,
  CAMPAIGN_RUN_STATUS,
  DELIVERY_MODE,
  DELIVERY_STATUS,
  SUBSCRIPTION_STATUS,
  deliveryDisplayDate,
  deliveryStatusLabel,
} from '../delivery/delivery.constants';
import { OPTION_STATUS, optionStatusLabel } from '../option/option-status';
import { TextBuilder, type CommandReply } from '../command/command.reply';
import type { StoredEntity } from '../command/entity.util';
import { userLabel, userLink } from '../command/user-format';

const TRIGGER_TYPE = 'POLL';
const ACTION_TYPE = 'SEND_MESSAGE';
const USER_PAGE_SIZE = 20;
const STATUS_USER_LIMIT = 20;

export type CampaignScope = 'only_not_delivered' | 'only_failed' | 'everyone';

interface PollCampaignPayload {
  send: boolean;
  text: string;
  entities?: StoredEntity[];
  chatId: string;
  pollMessageId: number;
  pollId: string;
  question: string;
  options: { optionBase64: string; text: string }[];
  messageLink?: string | null;
  publicVoters: boolean;
  multipleChoice: boolean;
  quiz: boolean;
}

interface PollTarget {
  extRef: string;
  chatId: string;
  pollMessageId: number;
  pollId: string;
  question: string;
  options: { optionBase64: string; text: string }[];
  messageLink: string | null;
  publicVoters: boolean;
  multipleChoice: boolean;
  quiz: boolean;
}

interface CampaignContext {
  trigger: {
    id: string;
    workflowId: string;
    extRef: string;
    status: string;
    isActive: boolean;
  };
  step: { id: string; configPayload: unknown };
  payload: PollCampaignPayload;
}

interface RecipientResolution {
  recipients: Recipient[];
  audienceSize: number;
  votersSize: number;
  nonVotersSize: number;
}

interface DeliveryCounts {
  total: number;
  done: number;
  failed: number;
  active: number;
  cancelled: number;
}

@Injectable()
export class PollCampaignService {
  private readonly logger = new Logger(PollCampaignService.name);
  private readonly launching = new Set<string>();

  constructor(
    private readonly prisma: PrismaService,
    private readonly telegram: TelegramClientService,
    private readonly audience: PollAudienceService,
  ) {}

  async selectFromReply(userId: bigint, event?: NewMessageEvent): Promise<string> {
    const target = await this.resolveFromReply(event);
    await this.upsertWorkflow(target);
    await this.setCurrentRef(userId, target.extRef);

    this.logger.log(
      {
        event: 'poll.campaign_selected',
        userId: userId.toString(),
        extRef: target.extRef,
      },
      PollCampaignService.name,
    );

    return [
      `Sondage sélectionné : ${target.question}`,
      `Lien : ${target.messageLink ?? 'indisponible'}`,
      `Options : ${target.options.length}`,
      '',
      'Définissez le message avec .sondage msg <message>, puis lancez avec .sondage send.',
      'Le lien direct vers le sondage sera ajouté automatiquement : Telegram interdit le forward d’un sondage à votants publics.',
    ].join('\n');
  }

  async list(userId: bigint): Promise<string> {
    const campaigns = await this.prisma.trigger.findMany({
      where: { triggerType: TRIGGER_TYPE },
      include: { workflow: true },
      orderBy: { workflow: { nom: 'asc' } },
    });
    if (campaigns.length === 0) return 'Aucune campagne de relance de sondage.';

    const current = await this.currentRef(userId);
    return campaigns
      .map((campaign, index) => {
        const marker = campaign.extRef === current ? '→' : ' ';
        return `${marker} ${index + 1}. ${campaign.workflow.nom} [${optionStatusLabel(campaign.status)}]`;
      })
      .join('\n');
  }

  async selectByIndex(userId: bigint, index: number): Promise<string> {
    const campaigns = await this.prisma.trigger.findMany({
      where: { triggerType: TRIGGER_TYPE },
      include: { workflow: true },
      orderBy: { workflow: { nom: 'asc' } },
    });
    const campaign = campaigns[index - 1];
    if (!campaign) throw new NotFoundException(`Aucune campagne à la position ${index}.`);

    await this.setCurrentRef(userId, campaign.extRef);
    return `Campagne courante : ${campaign.workflow.nom}`;
  }

  async configureMessage(
    userId: bigint,
    text: string,
    entities?: StoredEntity[],
  ): Promise<void> {
    const campaign = await this.currentCampaign(userId);
    const nextPayload: PollCampaignPayload = { ...campaign.payload, text };
    if (entities && entities.length > 0) nextPayload.entities = entities;
    else delete nextPayload.entities;

    await this.prisma.workflowStep.update({
      where: { id: campaign.step.id },
      data: { configPayload: nextPayload as unknown as Prisma.InputJsonValue },
    });
  }

  async send(userId: bigint): Promise<string> {
    const campaign = await this.currentCampaign(userId);
    this.assertSendable(campaign);
    const workflowId = campaign.trigger.workflowId;
    if (this.launching.has(workflowId)) {
      throw new NotFoundException('Une relance est déjà en préparation pour ce sondage.');
    }

    this.launching.add(workflowId);
    try {
      await this.assertNoActiveRun(campaign.trigger.id);

      const resolution = await this.resolveRecipients(campaign, 'only_not_delivered');
      if (resolution.recipients.length === 0) {
        if (resolution.nonVotersSize === 0) {
          return `Tous les membres ont répondu (${resolution.audienceSize} membre(s), ${resolution.votersSize} votant(s)).`;
        }
        return `Aucun non-répondant restant à relancer : ${resolution.nonVotersSize} non-répondant(s) ont déjà reçu le message.`;
      }

      const link = await this.telegram.buildMessageLink(
        campaign.payload.chatId,
        campaign.payload.pollMessageId,
      );
      const run = await this.launchRun(campaign, resolution.recipients, link, userId);

      this.logger.log(
        {
          event: 'poll.campaign_started',
          userId: userId.toString(),
          workflowId,
          runId: run.id,
          recipients: resolution.recipients.length,
        },
        PollCampaignService.name,
      );

      return [
        `Relance lancée pour ${resolution.recipients.length} destinataire(s) sur ${resolution.nonVotersSize} non-répondant(s).`,
        'Les envois sont traités progressivement pour respecter les limites Telegram.',
        'Suivi : .sondage status',
      ].join('\n');
    } finally {
      this.launching.delete(workflowId);
    }
  }

  async retry(userId: bigint): Promise<string> {
    const campaign = await this.currentCampaign(userId);
    this.assertSendable(campaign);
    const workflowId = campaign.trigger.workflowId;
    if (this.launching.has(workflowId)) {
      throw new NotFoundException('Une relance est déjà en préparation pour ce sondage.');
    }

    this.launching.add(workflowId);
    try {
      await this.assertNoActiveRun(campaign.trigger.id);

      const resolution = await this.resolveRecipients(campaign, 'only_failed');
      if (resolution.recipients.length === 0) return 'Aucun échec à reprendre.';

      const link = await this.telegram.buildMessageLink(
        campaign.payload.chatId,
        campaign.payload.pollMessageId,
      );
      const run = await this.launchRun(campaign, resolution.recipients, link, userId);

      this.logger.log(
        {
          event: 'poll.campaign_retry',
          userId: userId.toString(),
          workflowId,
          runId: run.id,
          recipients: resolution.recipients.length,
        },
        PollCampaignService.name,
      );

      return `Reprise lancée pour ${resolution.recipients.length} destinataire(s) en échec. Suivi : .sondage status`;
    } finally {
      this.launching.delete(workflowId);
    }
  }

  async status(userId: bigint): Promise<CommandReply> {
    const campaign = await this.currentCampaign(userId);
    const { trigger, payload } = campaign;

    let audienceSize: number | null = null;
    let votersSize = 0;
    let nonVotersSize = 0;
    let liveWarning: string | null = null;
    let closed = false;

    try {
      const { poll, options } = await this.refreshPoll(payload);
      closed = Boolean(poll.closed);
      const audience = await this.telegram.getChatAudience(payload.chatId);
      const voters = await this.telegram.getPollVotersAll(
        payload.chatId,
        payload.pollMessageId,
        options.map((option) => Buffer.from(option.optionBase64, 'base64')),
      );
      if (voters) {
        audienceSize = audience.members.size;
        votersSize = [...voters.keys()].filter((id) =>
          audience.members.has(id),
        ).length;
        nonVotersSize = Math.max(0, audienceSize - votersSize);
        await this.audience.syncNonVoters(
          trigger.workflowId,
          audience.members,
          voters,
          { markRemoved: audience.complete },
        );
        if (!audience.complete) {
          liveWarning = 'Liste des membres incomplète (permissions Telegram).';
        }
      } else {
        liveWarning = 'Liste des votants indisponible.';
      }
    } catch (error) {
      liveWarning = error instanceof Error ? error.message : String(error);
    }

    const [respondedCount, activeCount, latestRun] = await Promise.all([
      this.prisma.subscription.count({
        where: { workflowId: trigger.workflowId, status: SUBSCRIPTION_STATUS.RESPONDED },
      }),
      this.prisma.subscription.count({
        where: { workflowId: trigger.workflowId, status: SUBSCRIPTION_STATUS.ACTIVE },
      }),
      this.prisma.campaignRun.findFirst({
        where: { triggerId: trigger.id },
        orderBy: { startedAt: 'desc' },
      }),
    ]);

    const [runCounts, runDeliveryRows] = latestRun
      ? await Promise.all([
          this.countDeliveries(latestRun.id),
          this.prisma.delivery.findMany({
            where: { runId: latestRun.id },
            include: { user: true, subscription: true },
            orderBy: { createdAt: 'asc' },
            take: STATUS_USER_LIMIT,
          }),
        ])
      : [null, []];

    const builder = new TextBuilder()
      .line(`Sondage : ${payload.question}`)
      .line(`Lien : ${payload.messageLink ?? 'indisponible'}`)
      .line(`État : ${closed ? 'CLÔTURÉ' : optionStatusLabel(trigger.status)}`)
      .line(`Message : ${this.previewText(payload.text)}`)
      .line();

    if (audienceSize !== null) {
      builder
        .line(`Audience : ${audienceSize} membre(s)`)
        .line(`Votants : ${votersSize} · Non-répondants : ${nonVotersSize}`);
    } else {
      builder.line(`Audience : indisponible${liveWarning ? ` (${liveWarning})` : ''}`);
    }
    if (audienceSize !== null && liveWarning) {
      builder.line(`⚠️ ${liveWarning}`);
    }
    builder.line(`Abonnements : ${activeCount} ACTIVE · ${respondedCount} RESPONDED`);

    if (latestRun) {
      builder
        .line(`Dernier lancement : ${this.formatDate(latestRun.startedAt)} — ${latestRun.status}`)
        .line(
          `Ciblés : ${latestRun.targetCount} · DONE : ${runCounts?.done ?? 0} · FAILED : ${runCounts?.failed ?? 0} · en attente : ${runCounts?.active ?? 0} · annulés : ${runCounts?.cancelled ?? 0}`,
        );
    } else {
      builder.line('Aucun lancement.');
    }

    if (runDeliveryRows.length > 0) {
      builder.line().line('Destinataires :');
      for (const delivery of runDeliveryRows) {
        const profile = {
          username: delivery.user.username,
          displayName: delivery.user.displayName,
          idTelegram: delivery.userId,
        };
        const label = this.deliveryLabel(delivery, delivery.subscription.status);
        const date = deliveryDisplayDate(delivery);
        builder
          .pushLabel(userLabel(profile, delivery.userId), userLink(profile, delivery.userId))
          .line(
            ` — ${label}${date ? ` (${this.formatDate(date)})` : ''}${
              delivery.attempts > 0 ? ` · ${delivery.attempts} tentative(s)` : ''
            }`,
          );
      }
      if ((runCounts?.total ?? 0) > STATUS_USER_LIMIT) {
        builder.line(`… utilisez .sondage users 2 pour la suite.`);
      }
    }

    builder
      .line()
      .line('Commandes : .sondage users [page] | .sondage history | .sondage retry | .sondage export');
    return builder.build();
  }

  async users(userId: bigint, page = 1): Promise<CommandReply> {
    const campaign = await this.currentCampaign(userId);
    const latestRun = await this.prisma.campaignRun.findFirst({
      where: { triggerId: campaign.trigger.id },
      orderBy: { startedAt: 'desc' },
    });
    if (!latestRun) {
      return { text: 'Aucun lancement pour cette campagne. Utilisez .sondage send.' };
    }

    const total = await this.prisma.delivery.count({ where: { runId: latestRun.id } });
    if (total === 0) return { text: 'Aucun destinataire pour ce lancement.' };

    const pages = Math.max(1, Math.ceil(total / USER_PAGE_SIZE));
    const currentPage = Math.min(Math.max(1, page), pages);
    const deliveries = await this.prisma.delivery.findMany({
      where: { runId: latestRun.id },
      include: { user: true, subscription: true },
      orderBy: { createdAt: 'asc' },
      skip: (currentPage - 1) * USER_PAGE_SIZE,
      take: USER_PAGE_SIZE,
    });

    const builder = new TextBuilder()
      .line(
        `Destinataires du lancement ${this.formatDate(latestRun.startedAt)} (${total}) — page ${currentPage}/${pages}`,
      )
      .line();

    for (const delivery of deliveries) {
      const profile = {
        username: delivery.user.username,
        displayName: delivery.user.displayName,
        idTelegram: delivery.userId,
      };
      const label = this.deliveryLabel(delivery, delivery.subscription.status);
      const date = deliveryDisplayDate(delivery);
      const error = delivery.lastError
        ? ` · erreur : ${
            delivery.lastError.length > 120
              ? `${delivery.lastError.slice(0, 119)}…`
              : delivery.lastError
          }`
        : '';
      builder
        .pushLabel(userLabel(profile, delivery.userId), userLink(profile, delivery.userId))
        .line(
          ` — ${label}${date ? ` (${this.formatDate(date)})` : ''}${
            delivery.attempts > 0 ? ` · ${delivery.attempts} tentative(s)` : ''
          }${error}`,
        );
    }

    if (currentPage < pages) {
      builder.line().line(`Page suivante : .sondage users ${currentPage + 1}`);
    }
    return builder.build();
  }

  async history(userId: bigint): Promise<string> {
    const campaign = await this.currentCampaign(userId);
    const runs = await this.prisma.campaignRun.findMany({
      where: { triggerId: campaign.trigger.id },
      orderBy: { startedAt: 'desc' },
      take: 10,
    });
    if (runs.length === 0) return 'Aucun lancement enregistré.';

    const lines = ['Historique des lancements :'];
    for (const run of runs) {
      const counts = await this.countDeliveries(run.id);
      lines.push(
        `${this.formatDate(run.startedAt)} — ${run.status} — ciblés ${run.targetCount} · DONE ${counts.done} · FAILED ${counts.failed} · annulés ${counts.cancelled}`,
      );
    }
    return lines.join('\n');
  }

  async export(userId: bigint): Promise<CommandReply> {
    const campaign = await this.currentCampaign(userId);
    const subscriptions = await this.prisma.subscription.findMany({
      where: { workflowId: campaign.trigger.workflowId },
      include: {
        user: true,
        deliveries: { orderBy: { createdAt: 'desc' }, take: 1 },
      },
      orderBy: { createdAt: 'asc' },
    });

    const header = [
      'userId',
      'username',
      'displayName',
      'subscriptionStatus',
      'lastDeliveryStatus',
      'attempts',
      'lastError',
      'sentAt',
      'runId',
    ];
    const rows = subscriptions.map((subscription) => {
      const delivery = subscription.deliveries[0];
      return [
        subscription.userId.toString(),
        subscription.user.username ?? '',
        subscription.user.displayName ?? '',
        subscription.status,
        delivery?.status ?? '',
        String(delivery?.attempts ?? 0),
        delivery?.lastError ?? '',
        delivery?.sentAt?.toISOString() ?? '',
        delivery?.runId ?? '',
      ]
        .map((value) => this.csvEscape(value))
        .join(',');
    });

    const directory = join(process.cwd(), 'data', 'exports');
    await mkdir(directory, { recursive: true });
    const fileName = `sondage-${campaign.payload.pollId}-${new Date()
      .toISOString()
      .replace(/[:.]/g, '-')}.csv`;
    const filePath = join(directory, fileName);
    await writeFile(filePath, [header.join(','), ...rows].join('\n'), 'utf8');

    return {
      text: `Export CSV (${subscriptions.length} destinataire(s)) : ${fileName}`,
      file: { path: filePath, name: fileName },
    };
  }

  async stop(userId: bigint): Promise<string> {
    const campaign = await this.currentCampaign(userId);
    const workflowId = campaign.trigger.workflowId;
    if (this.launching.has(workflowId)) {
      throw new NotFoundException('Une relance est en préparation : réessayez dans un instant.');
    }

    this.launching.add(workflowId);
    try {
      await this.audience.cancelWorkflowActive(
        workflowId,
        DELIVERY_STATUS.CANCELLED,
      );
      await this.prisma.$transaction([
        this.prisma.trigger.update({
          where: { id: campaign.trigger.id },
          data: { status: OPTION_STATUS.FERME },
        }),
        this.prisma.campaignRun.updateMany({
          where: {
            triggerId: campaign.trigger.id,
            status: CAMPAIGN_RUN_STATUS.RUNNING,
          },
          data: {
            status: CAMPAIGN_RUN_STATUS.STOPPED,
            finishedAt: new Date(),
          },
        }),
      ]);

      this.logger.log(
        {
          event: 'poll.campaign_stopped',
          userId: userId.toString(),
          workflowId,
        },
        PollCampaignService.name,
      );
      return `Campagne arrêtée : ${campaign.payload.question}`;
    } finally {
      this.launching.delete(workflowId);
    }
  }

  async delete(userId: bigint): Promise<string> {
    const campaign = await this.currentCampaign(userId);
    const workflowId = campaign.trigger.workflowId;
    const ref = campaign.trigger.extRef;
    const question = campaign.payload.question;
    if (this.launching.has(workflowId)) {
      throw new NotFoundException('Une relance est en préparation : réessayez dans un instant.');
    }

    this.launching.add(workflowId);
    try {
      await this.audience.deleteWorkflowData(workflowId, ref);
      await this.prisma.user.updateMany({
        where: { currentPollRef: ref },
        data: { currentPollRef: null },
      });

      this.logger.log(
        {
          event: 'poll.campaign_deleted',
          userId: userId.toString(),
          workflowId,
        },
        PollCampaignService.name,
      );
      return `Campagne supprimée définitivement : ${question}`;
    } finally {
      this.launching.delete(workflowId);
    }
  }

  private assertSendable(campaign: CampaignContext): void {
    if (!campaign.payload.text.trim()) {
      throw new NotFoundException('Définissez d’abord le message avec .sondage msg <message>.');
    }
    if (!campaign.trigger.isActive) {
      throw new NotFoundException('Cette campagne est désactivée. Sélectionnez-la de nouveau avec .sondage.');
    }
    if (campaign.trigger.status === OPTION_STATUS.FERME) {
      throw new NotFoundException(
        'Cette campagne est arrêtée. Répondez de nouveau au sondage avec .sondage pour la relancer.',
      );
    }
  }

  private async assertNoActiveRun(triggerId: string): Promise<void> {
    const active = await this.prisma.delivery.count({
      where: {
        triggerId,
        status: { in: ACTIVE_DELIVERY_STATUSES },
      },
    });
    if (active > 0) {
      throw new NotFoundException(
        'Une relance est déjà en cours pour ce sondage. Suivez-la avec .sondage status.',
      );
    }
  }

  private async resolveRecipients(
    campaign: CampaignContext,
    scope: CampaignScope,
  ): Promise<RecipientResolution> {
    const { trigger, payload } = campaign;
    const { poll, options } = await this.refreshPoll(payload);
    if (poll.closed) {
      throw new NotFoundException('Le sondage est clôturé : aucune relance ne peut être envoyée.');
    }

    const audience = await this.telegram.getChatAudience(payload.chatId);
    if (!audience.complete) {
      throw new NotFoundException(
        'Impossible de lister tous les membres du groupe/canal (permissions Telegram). Réessayez avec un compte administrateur.',
      );
    }

    const voters = await this.telegram.getPollVotersAll(
      payload.chatId,
      payload.pollMessageId,
      options.map((option) => Buffer.from(option.optionBase64, 'base64')),
    );
    if (!voters) {
      throw new NotFoundException(
        'Impossible de récupérer la liste des votants (sondage anonyme, permissions ou limite Telegram).',
      );
    }

    await this.audience.syncNonVoters(
      trigger.workflowId,
      audience.members,
      voters,
      { markRemoved: true },
    );
    const recipients = await this.audience.activeRecipients(trigger.workflowId);
    const latestStatuses = await this.latestDeliveryStatuses(
      trigger.id,
      recipients.map((recipient) => recipient.subscriptionId),
    );

    const filtered = recipients.filter((recipient) => {
      const status = latestStatuses.get(recipient.subscriptionId);
      if (scope === 'everyone') return true;
      if (scope === 'only_failed') return status === DELIVERY_STATUS.FAILED;
      return (
        status !== DELIVERY_STATUS.DONE &&
        status !== DELIVERY_STATUS.DONE_UNSUBSCRIBED
      );
    });

    const votersSize = [...voters.keys()].filter((id) =>
      audience.members.has(id),
    ).length;
    return {
      recipients: filtered,
      audienceSize: audience.members.size,
      votersSize,
      nonVotersSize: Math.max(0, audience.members.size - votersSize),
    };
  }

  private async latestDeliveryStatuses(
    triggerId: string,
    subscriptionIds: string[],
  ): Promise<Map<string, string>> {
    if (subscriptionIds.length === 0) return new Map();

    const deliveries = await this.prisma.delivery.findMany({
      where: {
        triggerId,
        subscriptionId: { in: subscriptionIds },
      },
      orderBy: { createdAt: 'desc' },
      select: { subscriptionId: true, status: true },
    });

    const latest = new Map<string, string>();
    for (const delivery of deliveries) {
      if (!latest.has(delivery.subscriptionId)) {
        latest.set(delivery.subscriptionId, delivery.status);
      }
    }
    return latest;
  }

  private async launchRun(
    campaign: CampaignContext,
    recipients: Recipient[],
    link: string | null,
    operatorId: bigint,
  ): Promise<{ id: string }> {
    const { trigger, step, payload } = campaign;
    const run = await this.prisma.campaignRun.create({
      data: {
        workflowId: trigger.workflowId,
        triggerId: trigger.id,
        status: CAMPAIGN_RUN_STATUS.RUNNING,
        targetCount: recipients.length,
        operatorId,
        messageText: payload.text,
      },
    });

    const nextPayload: PollCampaignPayload = {
      ...payload,
      send: true,
      messageLink: link ?? payload.messageLink ?? null,
    };

    const { operations } = buildDeliveryOperations(this.prisma, {
      recipients,
      triggerId: trigger.id,
      stepId: step.id,
      runAt: new Date(),
      mode: DELIVERY_MODE.IMMEDIATE,
      deliveryStatus: DELIVERY_STATUS.PENDING,
      runId: run.id,
    });

    try {
      await this.prisma.$transaction([
        ...operations,
        this.prisma.trigger.update({
          where: { id: trigger.id },
          data: { status: OPTION_STATUS.EN_COURS, isActive: true },
        }),
        this.prisma.workflowStep.update({
          where: { id: step.id },
          data: { configPayload: nextPayload as unknown as Prisma.InputJsonValue },
        }),
      ]);
    } catch (error) {
      await this.prisma.campaignRun.update({
        where: { id: run.id },
        data: {
          status: CAMPAIGN_RUN_STATUS.FAILED,
          finishedAt: new Date(),
        },
      });
      throw error;
    }

    return run;
  }

  private async countDeliveries(runId: string): Promise<DeliveryCounts> {
    const deliveries = await this.prisma.delivery.findMany({
      where: { runId },
      select: { status: true },
    });
    const counts: DeliveryCounts = {
      total: deliveries.length,
      done: 0,
      failed: 0,
      active: 0,
      cancelled: 0,
    };
    for (const delivery of deliveries) {
      if (
        delivery.status === DELIVERY_STATUS.DONE ||
        delivery.status === DELIVERY_STATUS.DONE_UNSUBSCRIBED
      ) {
        counts.done += 1;
      } else if (delivery.status === DELIVERY_STATUS.FAILED) {
        counts.failed += 1;
      } else if (ACTIVE_DELIVERY_STATUSES.includes(delivery.status)) {
        counts.active += 1;
      } else {
        counts.cancelled += 1;
      }
    }
    return counts;
  }

  private deliveryLabel(
    delivery: Delivery,
    subscriptionStatus: string,
  ): string {
    if (subscriptionStatus === SUBSCRIPTION_STATUS.RESPONDED) return 'RESPONDED';
    if (
      subscriptionStatus === SUBSCRIPTION_STATUS.UNSUBSCRIBED ||
      subscriptionStatus === SUBSCRIPTION_STATUS.OPT_OUT
    ) {
      return 'UNSUBSCRIBED';
    }
    return deliveryStatusLabel(delivery.status);
  }

  private async refreshPoll(payload: PollCampaignPayload): Promise<{
    poll: Api.Poll;
    options: { optionBase64: string; text: string }[];
  }> {
    try {
      const message = await this.telegram.getPollMessage(
        payload.chatId,
        payload.pollMessageId,
      );
      if (!message || !(message.media instanceof Api.MessageMediaPoll)) {
        throw new NotFoundException(
          'Le sondage n’est plus accessible. Vérifiez qu’il existe toujours.',
        );
      }
      const poll = message.media.poll;
      if (!poll.publicVoters) {
        throw new NotFoundException(
          'Ce sondage est anonyme : Telegram ne permet pas de savoir qui a voté.',
        );
      }
      const answers = poll.answers.filter(
        (answer): answer is Api.PollAnswer => answer instanceof Api.PollAnswer,
      );
      if (answers.length === 0) {
        throw new NotFoundException('Aucune option trouvée dans ce sondage.');
      }
      return {
        poll,
        options: answers.map((answer) => ({
          optionBase64: Buffer.from(answer.option).toString('base64'),
          text: answer.text.text,
        })),
      };
    } catch (error) {
      if (error instanceof NotFoundException) throw error;
      throw new NotFoundException('Impossible de lire le sondage depuis Telegram.');
    }
  }

  private async resolveFromReply(event?: NewMessageEvent): Promise<PollTarget> {
    const message = event?.message;
    if (!message) {
      throw new NotFoundException('Répondez au message du sondage avec .sondage.');
    }

    const pollMessage = await message.getReplyMessage();
    if (!pollMessage || !(pollMessage.media instanceof Api.MessageMediaPoll)) {
      throw new NotFoundException('Répondez au message du sondage avec .sondage.');
    }

    const poll = pollMessage.media.poll;
    if (!poll.publicVoters) {
      throw new NotFoundException(
        'Ce sondage est anonyme : Telegram ne permet pas de savoir qui a voté. La relance des non-répondants est impossible.',
      );
    }

    const peer = pollMessage.peerId;
    if (peer instanceof Api.PeerUser) {
      throw new NotFoundException(
        'Le sondage doit être publié dans un supergroupe ou un canal.',
      );
    }
    if (peer instanceof Api.PeerChat) {
      throw new NotFoundException(
        'Les groupes basiques ne fournissent pas de lien direct vers un message. Utilisez un supergroupe ou un canal.',
      );
    }
    if (!(peer instanceof Api.PeerChannel)) {
      throw new NotFoundException(
        'Le sondage doit être publié dans un supergroupe ou un canal.',
      );
    }

    const chatId = pollMessage.chatId;
    if (chatId === undefined) {
      throw new NotFoundException('Chat du sondage introuvable.');
    }

    const answers = poll.answers.filter(
      (answer): answer is Api.PollAnswer => answer instanceof Api.PollAnswer,
    );
    if (answers.length === 0) {
      throw new NotFoundException('Aucune option trouvée dans ce sondage.');
    }

    const question = poll.question?.text ?? 'Sondage';
    const messageLink = await this.telegram.buildMessageLink(
      chatId.toString(),
      pollMessage.id,
    );

    return {
      extRef: poll.id.toString(),
      chatId: chatId.toString(),
      pollMessageId: pollMessage.id,
      pollId: poll.id.toString(),
      question,
      options: answers.map((answer) => ({
        optionBase64: Buffer.from(answer.option).toString('base64'),
        text: answer.text.text,
      })),
      messageLink,
      publicVoters: true,
      multipleChoice: Boolean(poll.multipleChoice),
      quiz: Boolean(poll.quiz),
    };
  }

  private async upsertWorkflow(target: PollTarget): Promise<{ id: string }> {
    const existing = await this.prisma.trigger.findUnique({
      where: {
        triggerType_extRef: { triggerType: TRIGGER_TYPE, extRef: target.extRef },
      },
      include: { workflow: { include: { steps: true } } },
    });

    if (existing) {
      const step = existing.workflow.steps.find(
        (candidate) => candidate.actionType === ACTION_TYPE,
      );
      if (step) {
        const current = this.payloadOf(step);
        const next: PollCampaignPayload = {
          ...current,
          chatId: target.chatId,
          pollMessageId: target.pollMessageId,
          pollId: target.pollId,
          question: target.question,
          options: target.options,
          messageLink: target.messageLink,
          publicVoters: true,
          multipleChoice: target.multipleChoice,
          quiz: target.quiz,
        };
        await this.prisma.workflowStep.update({
          where: { id: step.id },
          data: { configPayload: next as unknown as Prisma.InputJsonValue },
        });
      }
      await this.prisma.trigger.update({
        where: { id: existing.id },
        data: {
          isActive: true,
          ...(existing.status === OPTION_STATUS.FERME
            ? { status: OPTION_STATUS.EN_ATTENTE }
            : {}),
        },
      });
      return { id: existing.workflowId };
    }

    const payload: PollCampaignPayload = {
      send: false,
      text: '',
      chatId: target.chatId,
      pollMessageId: target.pollMessageId,
      pollId: target.pollId,
      question: target.question,
      options: target.options,
      messageLink: target.messageLink,
      publicVoters: true,
      multipleChoice: target.multipleChoice,
      quiz: target.quiz,
    };

    return this.prisma.workflow.create({
      data: {
        nom: `Relance - ${target.question}`,
        triggers: {
          create: { triggerType: TRIGGER_TYPE, extRef: target.extRef },
        },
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

  private async currentCampaign(userId: bigint): Promise<CampaignContext> {
    const ref = await this.currentRef(userId);
    if (!ref) {
      throw new NotFoundException(
        'Aucun sondage courant. Répondez au message du sondage avec .sondage.',
      );
    }

    const trigger = await this.prisma.trigger.findFirst({
      where: { extRef: ref, triggerType: TRIGGER_TYPE },
      include: { workflow: { include: { steps: true } } },
    });
    if (!trigger) {
      throw new NotFoundException(
        'Le sondage courant n’existe plus. Utilisez .sondage list.',
      );
    }

    const step = trigger.workflow.steps.find(
      (candidate) => candidate.actionType === ACTION_TYPE,
    );
    if (!step) {
      throw new NotFoundException('Configuration du sondage introuvable.');
    }

    return {
      trigger: {
        id: trigger.id,
        workflowId: trigger.workflowId,
        extRef: trigger.extRef,
        status: trigger.status,
        isActive: trigger.isActive,
      },
      step: { id: step.id, configPayload: step.configPayload },
      payload: this.payloadOf(step),
    };
  }

  private payloadOf(step: { configPayload: unknown }): PollCampaignPayload {
    const raw = step.configPayload as Partial<PollCampaignPayload> | null;
    return {
      send: false,
      text: '',
      chatId: '',
      pollMessageId: 0,
      pollId: '',
      question: '',
      options: [],
      publicVoters: false,
      multipleChoice: false,
      quiz: false,
      ...raw,
    };
  }

  private async currentRef(userId: bigint): Promise<string | null> {
    const user = await this.prisma.user.findUnique({ where: { idTelegram: userId } });
    return user?.currentPollRef ?? null;
  }

  private async setCurrentRef(userId: bigint, ref: string): Promise<void> {
    await this.prisma.user.upsert({
      where: { idTelegram: userId },
      create: { idTelegram: userId, currentPollRef: ref },
      update: { currentPollRef: ref },
    });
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

  private csvEscape(value: string): string {
    return /[",\n\r;]/.test(value) ? `"${value.replace(/"/g, '""')}"` : value;
  }
}
