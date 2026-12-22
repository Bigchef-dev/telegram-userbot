import { execSync } from 'node:child_process';
import { rmSync } from 'node:fs';
import { PrismaClient } from '@prisma/client';
import { PollAudienceService } from '../src/poll/poll-audience.service';
import type { PrismaService } from '../src/prisma/prisma.service';
import { ExecutionService } from '../src/queue/execution.service';
import { ReminderService } from '../src/reminder/reminder.service';
import type { TelegramClientService } from '../src/telegram/telegram-client.service';

const DATABASE_FILE = `/tmp/telegram-integration-${process.pid}.db`;
const DATABASE_URL = `file:${DATABASE_FILE}`;
const EXT_REF = '777:MA==';

jest.setTimeout(30000);

function createTelegram() {
  return {
    sendMessage: jest.fn().mockResolvedValue({ id: 1 }),
    deleteScheduledMessage: jest.fn().mockResolvedValue(undefined),
    getScheduledMessage: jest.fn().mockResolvedValue(null),
    getDisplayName: jest.fn().mockResolvedValue('Alice Martin'),
    getProfile: jest.fn().mockResolvedValue({ displayName: null, username: null }),
    getSelfId: jest.fn().mockResolvedValue('42'),
  };
}

describe('Delivery integration', () => {
  let prisma: PrismaClient;
  let telegram: ReturnType<typeof createTelegram>;
  let audience: PollAudienceService;
  let execution: ExecutionService;
  let reminders: ReminderService;
  let workflowId: string;
  let stepId: string;

  beforeAll(async () => {
    execSync('npx prisma db push --skip-generate', {
      env: { ...process.env, DATABASE_URL },
      stdio: 'ignore',
    });

    prisma = new PrismaClient({ datasources: { db: { url: DATABASE_URL } } });
    telegram = createTelegram();

    const prismaService = prisma as unknown as PrismaService;
    const telegramService = telegram as unknown as TelegramClientService;
    audience = new PollAudienceService(prismaService, telegramService);
    execution = new ExecutionService(prismaService, telegramService);
    reminders = new ReminderService(prismaService, telegramService, audience, execution);

    const workflow = await prisma.workflow.create({
      data: {
        nom: 'Rappel - Oui',
        triggers: { create: { triggerType: 'POLL_OPTION', extRef: EXT_REF } },
        steps: {
          create: {
            stepOrder: 1,
            actionType: 'SEND_MESSAGE',
            configPayload: {
              send: true,
              text: 'Rappel important',
              replyToOption: true,
              chatId: '12345',
              pollMessageId: 99,
              entities: [
                {
                  className: 'MessageEntityTextUrl',
                  offset: 0,
                  length: 'Rappel'.length,
                  url: 'https://example.com/page',
                },
              ],
            },
          },
        },
      },
      include: { steps: true },
    });
    workflowId = workflow.id;
    stepId = workflow.steps[0].id;

    await prisma.user.create({
      data: {
        idTelegram: 42n,
        displayName: 'Alice Martin',
        currentReminderRef: EXT_REF,
      },
    });
    await prisma.subscription.create({
      data: { userId: 42n, workflowId, status: 'ACTIVE' },
    });

    await prisma.user.create({
      data: { idTelegram: 43n, displayName: 'Fanny Le Nué' },
    });
    await prisma.subscription.create({
      data: { userId: 43n, workflowId, status: 'ACTIVE' },
    });
  });

  afterAll(async () => {
    await prisma.$disconnect();
    rmSync(DATABASE_FILE, { force: true });
  });

  it('moves a send from PENDING to DONE without Redis', async () => {
    await expect(reminders.send(42n)).resolves.toBe('Rappel en cours d’envoi.');

    expect(telegram.sendMessage).toHaveBeenCalledWith('43', 'Rappel important', {
      replyTo: undefined,
      entities: [
        expect.objectContaining({
          className: 'MessageEntityTextUrl',
          url: 'https://example.com/page',
        }),
      ],
    });

    const delivery = await prisma.delivery.findFirstOrThrow({ where: { userId: 43n } });
    expect(delivery.status).toBe('DONE');
    expect(delivery.sentAt).toBeInstanceOf(Date);

    const task = await prisma.executionTask.findFirstOrThrow({
      where: { deliveryId: delivery.id },
    });
    expect(task.status).toBe('COMPLETED');
  });

  it('shows the shared DONE state without the session user', async () => {
    const { text: status } = await reminders.status(42n);

    expect(status).toContain('Dernier envoi : DONE');
    expect(status).toContain('Envois des utilisateurs (1)');
    expect(status).toContain('Fanny Le Nué — DONE');
    expect(status).not.toContain('Alice Martin');
    expect(status).toContain('DONE: 1');
  });

  it('does not duplicate subscribers when sync runs twice', async () => {
    const voters = new Map([['43', { displayName: 'Fanny Le Nué', username: null }]]);
    await audience.syncVoters(workflowId, voters);
    await audience.syncVoters(workflowId, voters);

    const subscriptions = await prisma.subscription.findMany({
      where: { workflowId, userId: 43n },
    });
    expect(subscriptions).toHaveLength(1);
  });

  it('marks a removed voter as DONE_UNSUBSCRIBED', async () => {
    await audience.syncVoters(workflowId, new Map());

    const subscription = await prisma.subscription.findFirstOrThrow({
      where: { workflowId, userId: 43n },
    });
    expect(subscription.status).toBe('UNSUBSCRIBED');

    const delivery = await prisma.delivery.findFirstOrThrow({ where: { userId: 43n } });
    expect(delivery.status).toBe('DONE_UNSUBSCRIBED');

    const { text: status } = await reminders.status(42n);
    expect(status).toContain('Fanny Le Nué — DONE_UNSUBSCRIBED');
    expect(status).not.toContain('Alice Martin');
  });

  it('deletes the workflow and all its data', async () => {
    await expect(reminders.delete(42n)).resolves.toContain('supprimé définitivement');

    expect(await prisma.workflow.findUnique({ where: { id: workflowId } })).toBeNull();
    expect(await prisma.subscription.count({ where: { workflowId } })).toBe(0);
    expect(await prisma.delivery.count()).toBe(0);
    expect(await prisma.executionTask.count()).toBe(0);
    expect(await prisma.workflowStep.count({ where: { id: stepId } })).toBe(0);
  });
});
