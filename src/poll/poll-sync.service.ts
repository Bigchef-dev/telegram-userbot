import { Injectable, Logger } from '@nestjs/common';
import type { Prisma } from '@prisma/client';
import { Api } from 'teleproto';
import { PrismaService } from '../prisma/prisma.service';
import {
  TelegramAudienceError,
  TelegramClientService,
} from '../telegram/telegram-client.service';
import { PollAudienceService } from './poll-audience.service';
import {
  ACTIVE_DELIVERY_STATUSES,
  CAMPAIGN_RUN_STATUS,
  DELIVERY_STATUS,
} from '../delivery/delivery.constants';
import { OPTION_STATUS } from '../option/option-status';

type TriggerWithSteps = Prisma.TriggerGetPayload<{
  include: { workflow: { include: { steps: true } } };
}>;

interface PollCampaignPayload {
  chatId?: string;
  pollMessageId?: number;
  options?: { optionBase64: string; text: string }[];
}

@Injectable()
export class PollSyncService {
  private readonly logger = new Logger(PollSyncService.name);

  constructor(
    private readonly prisma: PrismaService,
    private readonly telegram: TelegramClientService,
    private readonly audience: PollAudienceService,
  ) {}

  async syncAll(): Promise<void> {
    const triggers = await this.prisma.trigger.findMany({
      where: {
        isActive: true,
        OR: [
          { triggerType: 'POLL_OPTION' },
          { triggerType: 'POLL', status: OPTION_STATUS.EN_COURS },
        ],
      },
      include: { workflow: { include: { steps: true } } },
    });

    for (const trigger of triggers) {
      if (trigger.triggerType === 'POLL') await this.syncPollTrigger(trigger);
      else await this.syncTrigger(trigger);
    }
  }

  private async syncTrigger(trigger: TriggerWithSteps): Promise<void> {
    const step = trigger.workflow.steps.find((candidate) => candidate.actionType === 'SEND_MESSAGE');
    const payload = step?.configPayload as { chatId?: string; pollMessageId?: number } | null;
    if (!payload?.chatId || payload.pollMessageId === undefined) return;

    const option = this.optionBytes(trigger.extRef);
    if (!option) return;

    const voters = await this.telegram.getPollVoters(
      payload.chatId,
      payload.pollMessageId,
      option,
    );
    // Liste indisponible (sondage anonyme, erreur réseau…) : on ne touche à rien.
    if (!voters) return this.logger.warn(
      {
        event: 'poll.sync_skipped',
        extRef: trigger.extRef,
        reason: 'voters_unavailable',
      },
      PollSyncService.name,
    );

    const { added, removed, reactivated } = await this.audience.syncVoters(
      trigger.workflowId,
      voters,
    );

    if (added > 0 || removed > 0 || reactivated > 0) {
      this.logger.log(
        {
          event: 'poll.sync',
          extRef: trigger.extRef,
          added,
          removed,
          reactivated,
        },
        PollSyncService.name,
      );
    }
  }

  private async syncPollTrigger(trigger: TriggerWithSteps): Promise<void> {
    const step = trigger.workflow.steps.find((candidate) => candidate.actionType === 'SEND_MESSAGE');
    const payload = step?.configPayload as PollCampaignPayload | null;
    if (!payload?.chatId || payload.pollMessageId === undefined) return;

    const message = await this.telegram
      .getPollMessage(payload.chatId, payload.pollMessageId)
      .catch(() => null);
    if (!message || !(message.media instanceof Api.MessageMediaPoll)) {
      return this.logger.warn(
        {
          event: 'poll.campaign_skipped',
          extRef: trigger.extRef,
          reason: 'poll_unavailable',
        },
        PollSyncService.name,
      );
    }

    if (message.media.poll.closed) {
      await this.stopClosedCampaign(trigger);
      return;
    }

    const answers = message.media.poll.answers.filter(
      (answer): answer is Api.PollAnswer => answer instanceof Api.PollAnswer,
    );
    const options =
      answers.length > 0
        ? answers.map((answer) => Buffer.from(answer.option))
        : (payload.options?.map((option) =>
            Buffer.from(option.optionBase64, 'base64'),
          ) ?? []);

    let audience: Awaited<ReturnType<TelegramClientService['getChatAudience']>>;
    try {
      audience = await this.telegram.getChatAudience(payload.chatId);
    } catch (error) {
      this.logger.warn(
        {
          event: 'poll.audience_unavailable',
          extRef: trigger.extRef,
          code: error instanceof TelegramAudienceError ? error.code : 'unavailable',
        },
        PollSyncService.name,
      );
      return;
    }

    const voters = await this.telegram.getPollVotersAll(
      payload.chatId,
      payload.pollMessageId,
      options,
    );
    if (!voters) {
      return this.logger.warn(
        {
          event: 'poll.campaign_skipped',
          extRef: trigger.extRef,
          reason: 'voters_unavailable',
        },
        PollSyncService.name,
      );
    }

    const { added, removed, reactivated, responded } =
      await this.audience.syncNonVoters(
        trigger.workflowId,
        audience.members,
        voters,
        { markRemoved: audience.complete },
      );

    await this.refreshCampaignRuns(trigger.id);

    if (added > 0 || removed > 0 || reactivated > 0 || responded > 0) {
      this.logger.log(
        {
          event: 'poll.campaign_sync',
          extRef: trigger.extRef,
          added,
          removed,
          reactivated,
          responded,
        },
        PollSyncService.name,
      );
    }
  }

  /** Met à jour les compteurs des runs et clôt ceux qui n'ont plus d'envoi actif. */
  private async refreshCampaignRuns(triggerId: string): Promise<void> {
    const runs = await this.prisma.campaignRun.findMany({
      where: { triggerId, status: CAMPAIGN_RUN_STATUS.RUNNING },
    });
    for (const run of runs) {
      const deliveries = await this.prisma.delivery.findMany({
        where: { runId: run.id },
        select: { status: true },
      });
      let sentCount = 0;
      let failedCount = 0;
      let cancelledCount = 0;
      let activeCount = 0;
      for (const delivery of deliveries) {
        if (
          delivery.status === DELIVERY_STATUS.DONE ||
          delivery.status === DELIVERY_STATUS.DONE_UNSUBSCRIBED
        ) {
          sentCount += 1;
        } else if (delivery.status === DELIVERY_STATUS.FAILED) {
          failedCount += 1;
        } else if (ACTIVE_DELIVERY_STATUSES.includes(delivery.status)) {
          activeCount += 1;
        } else {
          cancelledCount += 1;
        }
      }
      await this.prisma.campaignRun.update({
        where: { id: run.id },
        data: {
          sentCount,
          failedCount,
          cancelledCount,
          ...(activeCount === 0
            ? {
                status: CAMPAIGN_RUN_STATUS.COMPLETED,
                finishedAt: new Date(),
              }
            : {}),
        },
      });
    }
  }

  private async stopClosedCampaign(trigger: TriggerWithSteps): Promise<void> {
    await this.audience.cancelWorkflowActive(
      trigger.workflowId,
      DELIVERY_STATUS.CANCELLED,
    );
    await this.prisma.$transaction([
      this.prisma.trigger.update({
        where: { id: trigger.id },
        data: { status: OPTION_STATUS.FERME },
      }),
      this.prisma.campaignRun.updateMany({
        where: {
          triggerId: trigger.id,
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
        event: 'poll.campaign_closed',
        extRef: trigger.extRef,
        workflowId: trigger.workflowId,
      },
      PollSyncService.name,
    );
  }

  private optionBytes(extRef: string): Buffer | null {
    const separator = extRef.lastIndexOf(':');
    if (separator < 0) return null;
    const bytes = Buffer.from(extRef.slice(separator + 1), 'base64');
    return bytes.length > 0 ? bytes : null;
  }
}
