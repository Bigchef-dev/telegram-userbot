import { FloodWaitError } from 'teleproto/errors';
import type { PrismaService } from '../src/prisma/prisma.service';
import { ExecutionService } from '../src/queue/execution.service';
import type { TelegramClientService } from '../src/telegram/telegram-client.service';

describe('ExecutionService', () => {
  const createService = (claimedCount = 1, attempts = 1) => {
    const prisma = {
      executionTask: {
        updateMany: jest.fn().mockResolvedValue({ count: claimedCount }),
        findUnique: jest.fn().mockResolvedValue({
          attempts,
          step: {
            actionType: 'SEND_MESSAGE',
            configPayload: { send: true, text: 'Rappel', chatId: '123', pollMessageId: 42 },
          },
          subscription: { status: 'ACTIVE' },
          delivery: { id: 'delivery-1', status: 'PENDING' },
        }),
        findMany: jest.fn().mockResolvedValue([]),
        update: jest.fn().mockResolvedValue({}),
      },
      delivery: {
        findMany: jest.fn().mockResolvedValue([]),
        update: jest.fn().mockResolvedValue({}),
        updateMany: jest.fn().mockResolvedValue({ count: 1 }),
      },
      $transaction: jest.fn().mockResolvedValue([]),
    };
    const telegram = {
      sendMessage: jest.fn().mockResolvedValue({ id: 1 }),
      getScheduledMessage: jest.fn().mockResolvedValue(null),
    };
    const service = new ExecutionService(
      prisma as unknown as PrismaService,
      telegram as unknown as TelegramClientService,
    );
    return { service, prisma, telegram };
  };

  it('sends the reminder and marks the delivery as done', async () => {
    const { service, telegram, prisma } = createService();

    await service.execute('task-1');

    expect(telegram.sendMessage).toHaveBeenCalledWith('123', 'Rappel', { replyTo: 42 });
    expect(prisma.delivery.updateMany).toHaveBeenCalledWith({
      where: { id: 'delivery-1', status: { in: ['PENDING', 'SCHEDULED'] } },
      data: { status: 'SENDING', attempts: 1 },
    });
    expect(prisma.executionTask.update).toHaveBeenCalledWith({
      where: { id: 'task-1' },
      data: { status: 'COMPLETED' },
    });
    expect(prisma.delivery.update).toHaveBeenCalledWith({
      where: { id: 'delivery-1' },
      data: {
        status: 'DONE',
        sentAt: expect.any(Date),
        attempts: 1,
        lastError: null,
      },
    });
  });

  it('sends to the delivery target as a DM without replying to the poll', async () => {
    const { service, telegram, prisma } = createService();
    prisma.executionTask.findUnique.mockResolvedValueOnce({
      attempts: 1,
      step: {
        actionType: 'SEND_MESSAGE',
        configPayload: { send: true, text: 'Rappel', chatId: '123', pollMessageId: 42 },
      },
      subscription: { status: 'ACTIVE' },
      delivery: { id: 'delivery-1', status: 'PENDING', chatId: '43' },
    });

    await service.execute('task-1');

    expect(telegram.sendMessage).toHaveBeenCalledWith('43', 'Rappel', {
      replyTo: undefined,
    });
  });

  it('resends the stored hyperlink entities', async () => {
    const { service, telegram, prisma } = createService();
    prisma.executionTask.findUnique.mockResolvedValueOnce({
      attempts: 1,
      step: {
        actionType: 'SEND_MESSAGE',
        configPayload: {
          send: true,
          text: 'clique ici https://ex.com fin',
          chatId: '123',
          pollMessageId: 42,
          entities: [
            {
              className: 'MessageEntityTextUrl',
              offset: 11,
              length: 'https://ex.com'.length,
              url: 'https://example.com/page',
            },
          ],
        },
      },
      subscription: { status: 'ACTIVE' },
      delivery: { id: 'delivery-1', status: 'PENDING', chatId: '43' },
    });

    await service.execute('task-1');

    const [, , options] = telegram.sendMessage.mock.calls[0];
    expect(options.entities).toHaveLength(1);
    expect(options.entities[0].className).toBe('MessageEntityTextUrl');
    expect(options.entities[0].url).toBe('https://example.com/page');
  });

  it('ignores a task claimed by another worker', async () => {
    const { service, telegram } = createService(0);

    await service.execute('task-1');

    expect(telegram.sendMessage).not.toHaveBeenCalled();
  });

  it('does not send when the delivery was cancelled before processing', async () => {
    const { service, telegram, prisma } = createService();
    prisma.delivery.updateMany.mockResolvedValueOnce({ count: 0 });

    await service.execute('task-1');

    expect(telegram.sendMessage).not.toHaveBeenCalled();
    expect(prisma.executionTask.update).toHaveBeenCalledWith({
      where: { id: 'task-1' },
      data: { status: 'CANCELLED' },
    });
  });

  it('reschedules a failed delivery until the attempt limit', async () => {
    const { service, telegram, prisma } = createService(1, 1);
    telegram.sendMessage.mockRejectedValueOnce(new Error('Telegram indisponible'));

    await service.execute('task-1');

    expect(prisma.executionTask.update).toHaveBeenCalledWith({
      where: { id: 'task-1' },
      data: { status: 'PENDING', runAt: expect.any(Date) },
    });
    expect(prisma.delivery.update).toHaveBeenCalledWith({
      where: { id: 'delivery-1' },
      data: { status: 'PENDING', attempts: 1, lastError: 'Telegram indisponible' },
    });
  });

  it('marks the delivery as failed after three attempts', async () => {
    const { service, telegram, prisma } = createService(1, 3);
    telegram.sendMessage.mockRejectedValueOnce(new Error('Telegram indisponible'));

    await service.execute('task-1');

    expect(prisma.executionTask.update).toHaveBeenCalledWith({
      where: { id: 'task-1' },
      data: { status: 'FAILED' },
    });
    expect(prisma.delivery.update).toHaveBeenCalledWith({
      where: { id: 'delivery-1' },
      data: { status: 'FAILED', attempts: 3, lastError: 'Telegram indisponible' },
    });
  });

  it('marks a scheduled delivery as done once Telegram no longer lists it', async () => {
    const { service, prisma, telegram } = createService();
    prisma.delivery.findMany.mockResolvedValue([
      {
        id: 'delivery-1',
        mode: 'SCHEDULED',
        status: 'SCHEDULED',
        chatId: '123',
        externalMessageId: '55',
        scheduledFor: new Date(Date.now() - 5 * 60_000),
        createdAt: new Date(Date.now() - 10 * 60_000),
      },
    ]);
    telegram.getScheduledMessage.mockResolvedValue(null);

    await service.reconcileScheduledDeliveries();

    expect(telegram.getScheduledMessage).toHaveBeenCalledWith('123', 55);
    expect(prisma.delivery.update).toHaveBeenCalledWith({
      where: { id: 'delivery-1' },
      data: { status: 'DONE', sentAt: expect.any(Date) },
    });
  });

  it('keeps a scheduled delivery pending while Telegram still lists it', async () => {
    const { service, prisma, telegram } = createService();
    prisma.delivery.findMany.mockResolvedValue([
      {
        id: 'delivery-1',
        mode: 'SCHEDULED',
        status: 'SCHEDULED',
        chatId: '123',
        externalMessageId: '55',
        scheduledFor: new Date(Date.now() - 5 * 60_000),
        createdAt: new Date(Date.now() - 10 * 60_000),
      },
    ]);
    telegram.getScheduledMessage.mockResolvedValue({ id: 55 });

    await service.reconcileScheduledDeliveries();

    expect(prisma.delivery.update).not.toHaveBeenCalled();
  });

  it('appends the poll message link to the campaign DM', async () => {
    const { service, telegram, prisma } = createService();
    prisma.executionTask.findUnique.mockResolvedValueOnce({
      attempts: 1,
      step: {
        actionType: 'SEND_MESSAGE',
        configPayload: {
          send: true,
          text: 'Merci de voter',
          chatId: '123',
          pollMessageId: 42,
          messageLink: 'https://t.me/c/456/99',
        },
      },
      subscription: { status: 'ACTIVE' },
      delivery: { id: 'delivery-1', status: 'PENDING', chatId: '43' },
    });

    await service.execute('task-1');

    const [, text, options] = telegram.sendMessage.mock.calls[0];
    expect(text).toBe('Merci de voter\n\nRépondre au sondage');
    expect(options.entities).toHaveLength(1);
    expect(options.entities[0]).toMatchObject({
      className: 'MessageEntityTextUrl',
      offset: 'Merci de voter\n\n'.length,
      length: 'Répondre au sondage'.length,
      url: 'https://t.me/c/456/99',
    });
  });

  it('reschedules a flood wait without consuming a retry attempt', async () => {
    const { service, telegram, prisma } = createService(1, 1);
    telegram.sendMessage.mockRejectedValueOnce(
      new FloodWaitError({ request: {}, capture: 12 }),
    );

    await service.execute('task-1');

    expect(prisma.executionTask.update).toHaveBeenCalledWith({
      where: { id: 'task-1' },
      data: {
        status: 'PENDING',
        runAt: expect.any(Date),
        attempts: { decrement: 1 },
      },
    });
    expect(prisma.delivery.update).toHaveBeenCalledWith({
      where: { id: 'delivery-1' },
      data: {
        status: 'PENDING',
        attempts: 0,
        lastError: 'Flood wait Telegram : 12 s',
      },
    });
    expect(prisma.executionTask.update).not.toHaveBeenCalledWith({
      where: { id: 'task-1' },
      data: { status: 'FAILED' },
    });
  });

  it('restores the scheduled status after a flood wait', async () => {
    const { service, telegram, prisma } = createService(1, 1);
    prisma.executionTask.findUnique.mockResolvedValueOnce({
      attempts: 1,
      step: {
        actionType: 'SEND_MESSAGE',
        configPayload: { send: true, text: 'Rappel', chatId: '123', pollMessageId: 42 },
      },
      subscription: { status: 'ACTIVE' },
      delivery: {
        id: 'delivery-1',
        status: 'SCHEDULED',
        mode: 'SCHEDULED',
        chatId: '43',
      },
    });
    telegram.sendMessage.mockRejectedValueOnce(
      new FloodWaitError({ request: {}, capture: 5 }),
    );

    await service.execute('task-1');

    expect(prisma.delivery.update).toHaveBeenCalledWith({
      where: { id: 'delivery-1' },
      data: {
        status: 'SCHEDULED',
        attempts: 0,
        lastError: 'Flood wait Telegram : 5 s',
      },
    });
  });
});
