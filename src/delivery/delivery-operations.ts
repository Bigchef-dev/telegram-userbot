import { randomUUID } from 'node:crypto';
import type { Prisma } from '@prisma/client';
import type { PrismaService } from '../prisma/prisma.service';
import type { Recipient } from '../poll/poll-audience.service';

export interface DeliveryOperationsOptions {
  recipients: Recipient[];
  triggerId: string;
  stepId: string;
  runAt: Date;
  mode: string;
  deliveryStatus: string;
  runId?: string;
}

export interface DeliveryOperations {
  taskIds: string[];
  operations: Prisma.PrismaPromise<unknown>[];
}

/** Fabrique les deliveries et tâches d'un envoi, sans les exécuter. */
export function buildDeliveryOperations(
  prisma: PrismaService,
  options: DeliveryOperationsOptions,
): DeliveryOperations {
  const taskIds: string[] = [];
  const operations: Prisma.PrismaPromise<unknown>[] = [];

  for (const recipient of options.recipients) {
    const deliveryId = randomUUID();
    const taskId = randomUUID();
    taskIds.push(taskId);
    operations.push(
      prisma.delivery.create({
        data: {
          id: deliveryId,
          userId: recipient.userId,
          triggerId: options.triggerId,
          subscriptionId: recipient.subscriptionId,
          stepId: options.stepId,
          mode: options.mode,
          status: options.deliveryStatus,
          chatId: recipient.userId.toString(),
          scheduledFor: options.runAt,
          ...(options.runId ? { runId: options.runId } : {}),
        },
      }),
      prisma.executionTask.create({
        data: {
          id: taskId,
          subscriptionId: recipient.subscriptionId,
          stepId: options.stepId,
          deliveryId,
          runAt: options.runAt,
        },
      }),
    );
  }

  return { taskIds, operations };
}
