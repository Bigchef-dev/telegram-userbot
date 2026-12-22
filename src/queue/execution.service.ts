import { Injectable, Logger } from '@nestjs/common';
import type { Delivery } from '@prisma/client';
import { FloodWaitError } from 'teleproto/errors';
import { PrismaService } from '../prisma/prisma.service';
import { deserializeEntities, type StoredEntity } from '../command/entity.util';
import { TelegramClientService } from '../telegram/telegram-client.service';
import {
  DELIVERY_MODE,
  DELIVERY_STATUS,
  MAX_SEND_ATTEMPTS,
  RECONCILE_GRACE_MS,
  SCHEDULED_TIMEOUT_MS,
  STALE_PROCESSING_MS,
  retryDelayMs,
} from '../delivery/delivery.constants';

export interface ReminderPayload {
  send?: boolean;
  text?: string;
  chatId?: string;
  pollMessageId?: number;
  messageLink?: string | null;
  entities?: StoredEntity[];
}

@Injectable()
export class ExecutionService {
  private readonly logger = new Logger(ExecutionService.name);

  constructor(
    private readonly prisma: PrismaService,
    private readonly telegram: TelegramClientService,
  ) {}

  async findDueTaskIds(): Promise<string[]> {
    const now = new Date();
    const tasks = await this.prisma.executionTask.findMany({
      where: {
        OR: [
          { status: 'PENDING', runAt: { lte: now } },
          { status: 'PROCESSING', updatedAt: { lt: this.staleThreshold() } },
        ],
      },
      select: { id: true },
      orderBy: { runAt: 'asc' },
      take: 50,
    });
    return tasks.map((task) => task.id);
  }

  async execute(taskId: string): Promise<void> {
    const claimed = await this.prisma.executionTask.updateMany({
      where: {
        id: taskId,
        OR: [
          { status: 'PENDING' },
          { status: 'PROCESSING', updatedAt: { lt: this.staleThreshold() } },
        ],
      },
      data: { status: 'PROCESSING', attempts: { increment: 1 } },
    });
    if (claimed.count === 0) {
      this.logger.debug({ event: 'execution.skipped', reason: 'already_claimed', taskId }, ExecutionService.name);
      return;
    }

    const task = await this.prisma.executionTask.findUnique({
      where: { id: taskId },
      include: { step: true, subscription: true, delivery: true },
    });
    if (!task) {
      this.logger.debug({ event: 'execution.skipped', reason: 'task_deleted', taskId }, ExecutionService.name);
      return;
    }
    if (!task.delivery) {
      this.logger.warn({ event: 'execution.cancelled', reason: 'no_delivery', taskId }, ExecutionService.name);
      await this.prisma.executionTask.update({
        where: { id: taskId },
        data: { status: 'CANCELLED' },
      });
      return;
    }

    if (
      task.subscription.status !== 'ACTIVE' ||
      task.delivery.status === DELIVERY_STATUS.CANCELLED ||
      task.delivery.status === DELIVERY_STATUS.UNSUBSCRIBED
    ) {
      await this.cancel(
        taskId,
        task.delivery.id,
        task.delivery.status === DELIVERY_STATUS.UNSUBSCRIBED
          ? DELIVERY_STATUS.UNSUBSCRIBED
          : DELIVERY_STATUS.CANCELLED,
      );
      return;
    }

    try {
      const started = await this.prisma.delivery.updateMany({
        where: {
          id: task.delivery.id,
          status: { in: [DELIVERY_STATUS.PENDING, DELIVERY_STATUS.SCHEDULED] },
        },
        data: { status: DELIVERY_STATUS.SENDING, attempts: task.attempts },
      });
      if (started.count === 0) {
        this.logger.debug(
          { event: 'execution.skipped', reason: 'delivery_cancelled', taskId, deliveryId: task.delivery.id },
          ExecutionService.name,
        );
        await this.prisma.executionTask.update({
          where: { id: taskId },
          data: { status: 'CANCELLED' },
        });
        return;
      }
      await this.run(
        task.step.actionType,
        task.step.configPayload as ReminderPayload | null,
        task.delivery,
      );
      await this.prisma.$transaction([
        this.prisma.executionTask.update({
          where: { id: taskId },
          data: { status: 'COMPLETED' },
        }),
        this.prisma.delivery.update({
          where: { id: task.delivery.id },
          data: {
            status: DELIVERY_STATUS.DONE,
            sentAt: new Date(),
            attempts: task.attempts,
            lastError: null,
          },
        }),
      ]);
      this.logger.log(
        {
          event: 'execution.done',
          taskId,
          deliveryId: task.delivery.id,
          attempts: task.attempts,
        },
        ExecutionService.name,
      );
    } catch (error) {
      await this.fail(taskId, task.delivery, task.attempts, error);
    }
  }

  async reconcileScheduledDeliveries(): Promise<void> {
    const deliveries = await this.prisma.delivery.findMany({
      where: {
        mode: DELIVERY_MODE.SCHEDULED,
        status: DELIVERY_STATUS.SCHEDULED,
        externalMessageId: { not: null },
        scheduledFor: { lte: new Date(Date.now() - RECONCILE_GRACE_MS) },
      },
      orderBy: { scheduledFor: 'asc' },
      take: 50,
    });

    for (const delivery of deliveries) {
      try {
        await this.reconcile(delivery);
      } catch (error) {
        this.logger.error(
          { event: 'delivery.reconcile_failed', deliveryId: delivery.id, err: error },
          ExecutionService.name,
        );
      }
    }
  }

  private async reconcile(delivery: Delivery): Promise<void> {
    const scheduledFor = delivery.scheduledFor ?? delivery.createdAt;
    const messageId = Number(delivery.externalMessageId);
    let stillScheduled = false;

    if (delivery.chatId && Number.isInteger(messageId)) {
      try {
        const message = await this.telegram.getScheduledMessage(delivery.chatId, messageId);
        stillScheduled = message !== null;
      } catch (error) {
        // Repli heuristique : l'échéance est passée, on considère l'envoi effectué.
        this.logger.warn(
          {
            event: 'delivery.reconcile_check_failed',
            deliveryId: delivery.id,
            externalMessageId: delivery.externalMessageId,
            err: error,
          },
          ExecutionService.name,
        );
      }
    }

    if (stillScheduled) {
      if (Date.now() - scheduledFor.getTime() >= SCHEDULED_TIMEOUT_MS) {
        await this.prisma.delivery.update({
          where: { id: delivery.id },
          data: {
            status: DELIVERY_STATUS.FAILED,
            lastError: 'Message toujours programmé après le délai imparti.',
          },
        });
      }
      return;
    }

    await this.prisma.delivery.update({
      where: { id: delivery.id },
      data: { status: DELIVERY_STATUS.DONE, sentAt: scheduledFor },
    });
    this.logger.log(
      { event: 'delivery.done', deliveryId: delivery.id, sentAt: scheduledFor },
      ExecutionService.name,
    );
  }

  private async run(
    actionType: string,
    payload: ReminderPayload | null,
    delivery: Delivery,
  ): Promise<void> {
    if (actionType !== 'SEND_MESSAGE') {
      this.logger.warn({ event: 'execution.unsupported_action', actionType }, ExecutionService.name);
      return;
    }
    const chatId = delivery.chatId ?? payload?.chatId;
    if (!payload?.send || !payload.text || !chatId) {
      this.logger.warn({ event: 'execution.incomplete_payload', actionType }, ExecutionService.name);
      return;
    }

    // DM : chatId = identifiant du destinataire. Message de groupe : replyTo le sondage.
    const replyTo =
      payload.chatId && chatId === payload.chatId ? payload.pollMessageId : undefined;
    const { text, entities } = this.buildMessage(payload);
    await this.telegram.sendMessage(chatId, text, { replyTo, entities });
  }

  private buildMessage(payload: ReminderPayload): {
    text: string;
    entities?: ReturnType<typeof deserializeEntities>;
  } {
    const text = payload.text ?? '';
    const link = payload.messageLink;
    if (!link || text.includes(link)) {
      return { text, entities: deserializeEntities(payload.entities) };
    }

    const label = 'Répondre au sondage';
    const separator = text.length > 0 ? '\n\n' : '';
    const stored: StoredEntity[] = [
      ...(payload.entities ?? []),
      {
        className: 'MessageEntityTextUrl',
        offset: text.length + separator.length,
        length: label.length,
        url: link,
      },
    ];
    return {
      text: `${text}${separator}${label}`,
      entities: deserializeEntities(stored),
    };
  }

  private async fail(
    taskId: string,
    delivery: Delivery,
    attempts: number,
    error: unknown,
  ): Promise<void> {
    const message = this.errorMessage(error);

    // Un flood wait n'est pas un échec : on repousse la tâche sans consommer
    // de tentative, sinon les gros envois s'arrêteraient après 3 messages.
    if (error instanceof FloodWaitError) {
      const waitMs = Math.max(1, error.seconds) * 1000;
      const runAt = new Date(Date.now() + waitMs);
      await this.prisma.$transaction([
        this.prisma.executionTask.update({
          where: { id: taskId },
          data: { status: 'PENDING', runAt, attempts: { decrement: 1 } },
        }),
        this.prisma.delivery.update({
          where: { id: delivery.id },
          data: {
            status:
              delivery.mode === DELIVERY_MODE.SCHEDULED
                ? DELIVERY_STATUS.SCHEDULED
                : DELIVERY_STATUS.PENDING,
            attempts: Math.max(0, attempts - 1),
            lastError: `Flood wait Telegram : ${error.seconds} s`,
          },
        }),
      ]);
      this.logger.warn(
        {
          event: 'execution.flood_wait',
          taskId,
          deliveryId: delivery.id,
          seconds: error.seconds,
          runAt: runAt.toISOString(),
        },
        ExecutionService.name,
      );
      return;
    }

    this.logger.error(
      {
        event: 'execution.failed',
        taskId,
        deliveryId: delivery.id,
        attempt: attempts,
        maxAttempts: MAX_SEND_ATTEMPTS,
        willRetry: attempts < MAX_SEND_ATTEMPTS,
        err: error,
      },
      ExecutionService.name,
    );

    if (attempts < MAX_SEND_ATTEMPTS) {
      const runAt = new Date(Date.now() + retryDelayMs(attempts));
      await this.prisma.$transaction([
        this.prisma.executionTask.update({
          where: { id: taskId },
          data: { status: 'PENDING', runAt },
        }),
        this.prisma.delivery.update({
          where: { id: delivery.id },
          data: { status: DELIVERY_STATUS.PENDING, attempts, lastError: message },
        }),
      ]);
      return;
    }

    await this.prisma.$transaction([
      this.prisma.executionTask.update({
        where: { id: taskId },
        data: { status: 'FAILED' },
      }),
      this.prisma.delivery.update({
        where: { id: delivery.id },
        data: { status: DELIVERY_STATUS.FAILED, attempts, lastError: message },
      }),
    ]);
  }

  private async cancel(
    taskId: string,
    deliveryId: string,
    deliveryStatus: string = DELIVERY_STATUS.CANCELLED,
  ): Promise<void> {
    await this.prisma.$transaction([
      this.prisma.executionTask.update({
        where: { id: taskId },
        data: { status: 'CANCELLED' },
      }),
      this.prisma.delivery.update({
        where: { id: deliveryId },
        data: { status: deliveryStatus },
      }),
    ]);
  }

  private staleThreshold(): Date {
    return new Date(Date.now() - STALE_PROCESSING_MS);
  }

  private errorMessage(error: unknown): string {
    return error instanceof Error ? error.message : String(error);
  }
}
