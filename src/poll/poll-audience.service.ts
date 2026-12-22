import { Injectable, Logger } from '@nestjs/common';
import type { Prisma } from '@prisma/client';
import { PrismaService } from '../prisma/prisma.service';
import { TelegramClientService } from '../telegram/telegram-client.service';
import type {
  PollAudienceMember,
  PollVoter,
} from '../telegram/telegram-client.service';
import {
  ACTIVE_DELIVERY_STATUSES,
  DELIVERY_STATUS,
  SUBSCRIPTION_STATUS,
} from '../delivery/delivery.constants';

export interface EnsureSubscriberOptions {
  currentReminderRef?: string;
  displayName?: string | null;
  username?: string | null;
}

export interface SyncResult {
  added: number;
  removed: number;
  reactivated: number;
}

export interface NonVoterSyncResult extends SyncResult {
  responded: number;
}

export interface Recipient {
  subscriptionId: string;
  userId: bigint;
}

@Injectable()
export class PollAudienceService {
  private readonly logger = new Logger(PollAudienceService.name);

  constructor(
    private readonly prisma: PrismaService,
    private readonly telegram: TelegramClientService,
  ) {}

  /**
   * Point d'entrée unique pour rattacher un utilisateur à un pointeur :
   * crée l'utilisateur et l'abonnement si nécessaire, réactive un désinscrit.
   */
  async ensureSubscriber(
    userId: bigint,
    workflowId: string,
    options: EnsureSubscriberOptions = {},
  ): Promise<{ created: boolean; reactivated: boolean }> {
    const userData = {
      ...(options.currentReminderRef !== undefined
        ? { currentReminderRef: options.currentReminderRef }
        : {}),
      ...(options.displayName ? { displayName: options.displayName } : {}),
      ...(options.username ? { username: options.username } : {}),
    };

    await this.prisma.user.upsert({
      where: { idTelegram: userId },
      create: { idTelegram: userId, ...userData },
      update: userData,
    });

    const existing = await this.prisma.subscription.findUnique({
      where: { userId_workflowId: { userId, workflowId } },
    });

    if (!existing) {
      try {
        await this.prisma.subscription.create({
          data: { userId, workflowId, status: SUBSCRIPTION_STATUS.ACTIVE },
        });
        return { created: true, reactivated: false };
      } catch (error) {
        const raced = await this.prisma.subscription.findUnique({
          where: { userId_workflowId: { userId, workflowId } },
        });
        if (!raced) throw error;
        return { created: false, reactivated: false };
      }
    }

    if (existing.status === SUBSCRIPTION_STATUS.UNSUBSCRIBED) {
      await this.prisma.subscription.update({
        where: { id: existing.id },
        data: { status: SUBSCRIPTION_STATUS.ACTIVE },
      });
      return { created: false, reactivated: true };
    }

    return { created: false, reactivated: false };
  }

  /**
   * Réconcilie la liste des votants d'un pointeur avec les abonnements.
   * Idempotent : deux passages consécutifs ne créent pas de doublon.
   */
  async syncVoters(workflowId: string, voters: Map<string, PollVoter>): Promise<SyncResult> {
    const selfId = await this.telegram.getSelfId();
    const subscriptions = await this.prisma.subscription.findMany({
      where: { workflowId },
    });
    const byUser = new Map(
      subscriptions.map((subscription) => [subscription.userId.toString(), subscription]),
    );

    let added = 0;
    let removed = 0;
    let reactivated = 0;

    for (const [rawUserId, profile] of voters) {
      // Le compte de la session Telegram est l'opérateur : jamais un destinataire.
      if (selfId === rawUserId) continue;

      const userId = BigInt(rawUserId);
      const existing = byUser.get(rawUserId);

      if (!existing) {
        const result = await this.ensureSubscriber(userId, workflowId, profile);
        if (result.created) added += 1;
        continue;
      }

      if (existing.status === SUBSCRIPTION_STATUS.UNSUBSCRIBED) {
        const result = await this.ensureSubscriber(userId, workflowId, profile);
        if (result.reactivated) reactivated += 1;
        continue;
      }

      if (profile.displayName || profile.username) {
        await this.prisma.user.update({
          where: { idTelegram: userId },
          data: {
            ...(profile.displayName ? { displayName: profile.displayName } : {}),
            ...(profile.username ? { username: profile.username } : {}),
          },
        });
      }
    }

    for (const subscription of subscriptions) {
      if (selfId === subscription.userId.toString()) continue;
      if (voters.has(subscription.userId.toString())) continue;
      if (subscription.status !== SUBSCRIPTION_STATUS.ACTIVE) continue;
      await this.unsubscribe(subscription);
      removed += 1;
    }

    return { added, removed, reactivated };
  }

  /**
   * Réconcilie l'audience d'un sondage entier avec les abonnements :
   * - un membre qui n'a voté pour aucune option reste/Devient destinataire ACTIVE ;
   * - un membre qui a voté passe RESPONDED et ses envois en attente sont annulés ;
   * - un membre sorti du groupe/canal passe UNSUBSCRIBED.
   */
  async syncNonVoters(
    workflowId: string,
    audience: Map<string, PollAudienceMember>,
    voters: Map<string, PollVoter>,
    options: { markRemoved?: boolean } = {},
  ): Promise<NonVoterSyncResult> {
    const selfId = await this.telegram.getSelfId();
    const subscriptions = await this.prisma.subscription.findMany({
      where: { workflowId },
    });
    const byUser = new Map(
      subscriptions.map((subscription) => [subscription.userId.toString(), subscription]),
    );

    let added = 0;
    let removed = 0;
    let reactivated = 0;
    let responded = 0;

    for (const [rawUserId, profile] of audience) {
      if (selfId === rawUserId) continue;
      const existing = byUser.get(rawUserId);
      const hasVoted = voters.has(rawUserId);

      if (!existing) {
        if (hasVoted) continue;
        const result = await this.ensureSubscriber(profile.userId, workflowId, {
          displayName: profile.displayName,
          username: profile.username,
        });
        if (result.created) added += 1;
        continue;
      }

      if (hasVoted) {
        if (existing.status !== SUBSCRIPTION_STATUS.RESPONDED) {
          await this.cancelActive(existing.id, DELIVERY_STATUS.CANCELLED);
          await this.prisma.subscription.update({
            where: { id: existing.id },
            data: { status: SUBSCRIPTION_STATUS.RESPONDED },
          });
          responded += 1;
        }
        continue;
      }

      if (existing.status === SUBSCRIPTION_STATUS.RESPONDED) {
        await this.ensureSubscriber(profile.userId, workflowId, {
          displayName: profile.displayName,
          username: profile.username,
        });
        await this.prisma.subscription.update({
          where: { id: existing.id },
          data: { status: SUBSCRIPTION_STATUS.ACTIVE },
        });
        reactivated += 1;
        continue;
      }

      if (existing.status === SUBSCRIPTION_STATUS.UNSUBSCRIBED) {
        const result = await this.ensureSubscriber(profile.userId, workflowId, {
          displayName: profile.displayName,
          username: profile.username,
        });
        if (result.reactivated) reactivated += 1;
        continue;
      }

      if (profile.displayName || profile.username) {
        await this.prisma.user.update({
          where: { idTelegram: profile.userId },
          data: {
            ...(profile.displayName ? { displayName: profile.displayName } : {}),
            ...(profile.username ? { username: profile.username } : {}),
          },
        });
      }
    }

    if (options.markRemoved === false) {
      return { added, removed, reactivated, responded };
    }

    for (const subscription of subscriptions) {
      if (selfId === subscription.userId.toString()) continue;
      if (audience.has(subscription.userId.toString())) continue;
      if (subscription.status === SUBSCRIPTION_STATUS.UNSUBSCRIBED) continue;
      await this.cancelActive(subscription.id, DELIVERY_STATUS.UNSUBSCRIBED);
      await this.prisma.subscription.update({
        where: { id: subscription.id },
        data: { status: SUBSCRIPTION_STATUS.UNSUBSCRIBED },
      });
      removed += 1;
    }

    return { added, removed, reactivated, responded };
  }

  /** Destinataires actifs d'un pointeur, hors compte de la session. */
  async activeRecipients(workflowId: string): Promise<Recipient[]> {
    const selfId = await this.telegram.getSelfId();
    const subscriptions = await this.prisma.subscription.findMany({
      where: { workflowId, status: SUBSCRIPTION_STATUS.ACTIVE },
      select: { id: true, userId: true },
      orderBy: { userId: 'asc' },
    });
    return subscriptions
      .filter((subscription) => selfId !== subscription.userId.toString())
      .map((subscription) => ({
        subscriptionId: subscription.id,
        userId: subscription.userId,
      }));
  }

  async cancelWorkflowActive(workflowId: string, deliveryStatus: string): Promise<number> {
    const subscriptions = await this.prisma.subscription.findMany({
      where: { workflowId },
      select: { id: true },
    });
    let cancelled = 0;
    for (const subscription of subscriptions) {
      cancelled += await this.cancelActive(subscription.id, deliveryStatus);
    }
    return cancelled;
  }

  async markOptOut(userId: bigint, workflowId: string): Promise<boolean> {
    const subscription = await this.prisma.subscription.findUnique({
      where: { userId_workflowId: { userId, workflowId } },
    });
    if (!subscription) return false;

    await this.cancelActive(subscription.id, DELIVERY_STATUS.CANCELLED);
    await this.prisma.subscription.update({
      where: { id: subscription.id },
      data: { status: SUBSCRIPTION_STATUS.OPT_OUT },
    });
    return true;
  }

  async cancelActive(subscriptionId: string, deliveryStatus: string): Promise<number> {
    const deliveries = await this.prisma.delivery.findMany({
      where: {
        subscriptionId,
        status: { in: ACTIVE_DELIVERY_STATUSES },
      },
    });
    if (deliveries.length === 0) return 0;

    for (const delivery of deliveries) {
      if (
        delivery.status !== DELIVERY_STATUS.SCHEDULED ||
        !delivery.chatId ||
        !delivery.externalMessageId
      ) {
        continue;
      }
      try {
        await this.telegram.deleteScheduledMessage(
          delivery.chatId,
          Number(delivery.externalMessageId),
        );
      } catch (error) {
        this.logger.warn(
          {
            event: 'telegram.delete_scheduled_failed',
            deliveryId: delivery.id,
            externalMessageId: delivery.externalMessageId,
            err: error,
          },
          PollAudienceService.name,
        );
      }
    }

    const ids = deliveries.map((delivery) => delivery.id);
    await this.prisma.$transaction([
      this.prisma.delivery.updateMany({
        where: { id: { in: ids } },
        data: { status: deliveryStatus },
      }),
      this.prisma.executionTask.updateMany({
        where: { deliveryId: { in: ids } },
        data: { status: 'CANCELLED' },
      }),
    ]);
    return deliveries.length;
  }

  async deleteWorkflowData(workflowId: string, extRef: string): Promise<void> {
    const subscriptions = await this.prisma.subscription.findMany({
      where: { workflowId },
      select: { id: true },
    });
    const subscriptionIds = subscriptions.map((subscription) => subscription.id);

    const activeDeliveries = subscriptionIds.length
      ? await this.prisma.delivery.findMany({
          where: {
            subscriptionId: { in: subscriptionIds },
            status: { in: ACTIVE_DELIVERY_STATUSES },
          },
        })
      : [];

    for (const delivery of activeDeliveries) {
      if (
        delivery.status !== DELIVERY_STATUS.SCHEDULED ||
        !delivery.chatId ||
        !delivery.externalMessageId
      ) {
        continue;
      }
      try {
        await this.telegram.deleteScheduledMessage(
          delivery.chatId,
          Number(delivery.externalMessageId),
        );
      } catch (error) {
        this.logger.warn(
          {
            event: 'telegram.delete_scheduled_failed',
            deliveryId: delivery.id,
            externalMessageId: delivery.externalMessageId,
            err: error,
          },
          PollAudienceService.name,
        );
      }
    }

    const operations: Prisma.PrismaPromise<unknown>[] = [
      this.prisma.user.updateMany({
        where: { currentReminderRef: extRef },
        data: { currentReminderRef: null },
      }),
    ];
    if (subscriptionIds.length > 0) {
      operations.push(
        this.prisma.executionTask.deleteMany({
          where: { subscriptionId: { in: subscriptionIds } },
        }),
        this.prisma.delivery.deleteMany({
          where: { subscriptionId: { in: subscriptionIds } },
        }),
        this.prisma.subscription.deleteMany({ where: { workflowId } }),
      );
    }
    operations.push(this.prisma.workflow.delete({ where: { id: workflowId } }));
    await this.prisma.$transaction(operations);
  }

  private async unsubscribe(subscription: { id: string }): Promise<void> {
    const cancelled = await this.cancelActive(
      subscription.id,
      DELIVERY_STATUS.UNSUBSCRIBED,
    );
    const latest = await this.prisma.delivery.findFirst({
      where: { subscriptionId: subscription.id },
      orderBy: { createdAt: 'desc' },
    });

    const operations: Prisma.PrismaPromise<unknown>[] = [];
    if (cancelled === 0 && latest?.status === DELIVERY_STATUS.DONE) {
      operations.push(
        this.prisma.delivery.update({
          where: { id: latest.id },
          data: { status: DELIVERY_STATUS.DONE_UNSUBSCRIBED },
        }),
      );
    }
    operations.push(
      this.prisma.subscription.update({
        where: { id: subscription.id },
        data: { status: SUBSCRIPTION_STATUS.UNSUBSCRIBED },
      }),
    );
    await this.prisma.$transaction(operations);
  }
}
