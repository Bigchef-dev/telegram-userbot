import { PollAudienceService } from '../src/poll/poll-audience.service';
import type { PrismaService } from '../src/prisma/prisma.service';
import type { TelegramClientService } from '../src/telegram/telegram-client.service';

const VOTERS = new Map([['42', { displayName: 'Alice Martin', username: 'alice' }]]);

function createService() {
  const prisma = {
    user: { upsert: jest.fn(), update: jest.fn(), updateMany: jest.fn() },
    subscription: {
      findUnique: jest.fn().mockResolvedValue(null),
      create: jest.fn().mockResolvedValue({}),
      update: jest.fn(),
      findMany: jest.fn().mockResolvedValue([]),
      deleteMany: jest.fn(),
    },
    delivery: {
      findMany: jest.fn().mockResolvedValue([]),
      findFirst: jest.fn().mockResolvedValue(null),
      updateMany: jest.fn(),
      update: jest.fn(),
      deleteMany: jest.fn(),
    },
    executionTask: {
      updateMany: jest.fn(),
      deleteMany: jest.fn(),
    },
    workflow: { delete: jest.fn() },
    $transaction: jest.fn().mockResolvedValue([]),
  };
  const telegram = {
    deleteScheduledMessage: jest.fn().mockResolvedValue(undefined),
    getSelfId: jest.fn().mockResolvedValue(null),
  };

  const service = new PollAudienceService(
    prisma as unknown as PrismaService,
    telegram as unknown as TelegramClientService,
  );
  return { service, prisma, telegram };
}

describe('PollAudienceService', () => {
  it('creates the user and subscription for a new voter', async () => {
    const { service, prisma } = createService();

    await expect(
      service.ensureSubscriber(42n, 'workflow-1', {
        currentReminderRef: 'ref',
        displayName: 'Alice Martin',
        username: 'alice',
      }),
    ).resolves.toEqual({ created: true, reactivated: false });

    expect(prisma.user.upsert).toHaveBeenCalledWith({
      where: { idTelegram: 42n },
      create: {
        idTelegram: 42n,
        currentReminderRef: 'ref',
        displayName: 'Alice Martin',
        username: 'alice',
      },
      update: {
        currentReminderRef: 'ref',
        displayName: 'Alice Martin',
        username: 'alice',
      },
    });
    expect(prisma.subscription.create).toHaveBeenCalledWith({
      data: { userId: 42n, workflowId: 'workflow-1', status: 'ACTIVE' },
    });
  });

  it('reactivates an unsubscribed user', async () => {
    const { service, prisma } = createService();
    prisma.subscription.findUnique.mockResolvedValue({
      id: 'sub-1',
      status: 'UNSUBSCRIBED',
    });

    await expect(service.ensureSubscriber(42n, 'workflow-1')).resolves.toEqual({
      created: false,
      reactivated: true,
    });

    expect(prisma.subscription.update).toHaveBeenCalledWith({
      where: { id: 'sub-1' },
      data: { status: 'ACTIVE' },
    });
    expect(prisma.subscription.create).not.toHaveBeenCalled();
  });

  it('does not create a duplicate for an active subscriber', async () => {
    const { service, prisma } = createService();
    prisma.subscription.findUnique.mockResolvedValue({ id: 'sub-1', status: 'ACTIVE' });

    await expect(service.ensureSubscriber(42n, 'workflow-1')).resolves.toEqual({
      created: false,
      reactivated: false,
    });
    expect(prisma.subscription.create).not.toHaveBeenCalled();
  });

  it('adds a new voter only once across two syncs', async () => {
    const { service, prisma } = createService();

    await expect(service.syncVoters('workflow-1', VOTERS)).resolves.toEqual({
      added: 1,
      removed: 0,
      reactivated: 0,
    });
    expect(prisma.subscription.create).toHaveBeenCalledTimes(1);

    prisma.subscription.findMany.mockResolvedValue([
      { id: 'sub-1', userId: 42n, status: 'ACTIVE', deliveries: [] },
    ]);
    prisma.subscription.create.mockClear();

    await expect(service.syncVoters('workflow-1', VOTERS)).resolves.toEqual({
      added: 0,
      removed: 0,
      reactivated: 0,
    });
    expect(prisma.subscription.create).not.toHaveBeenCalled();
  });

  it('ignores the session user when syncing voters', async () => {
    const { service, prisma, telegram } = createService();
    telegram.getSelfId.mockResolvedValue('42');

    await service.syncVoters('workflow-1', VOTERS);
    expect(prisma.user.upsert).not.toHaveBeenCalled();
    expect(prisma.subscription.create).not.toHaveBeenCalled();

    prisma.subscription.findMany.mockResolvedValue([
      { id: 'sub-self', userId: 42n, status: 'ACTIVE', deliveries: [] },
    ]);
    await service.syncVoters('workflow-1', new Map());

    expect(prisma.subscription.update).not.toHaveBeenCalled();
  });

  it('returns active recipients excluding the session user', async () => {
    const { service, prisma, telegram } = createService();
    telegram.getSelfId.mockResolvedValue('42');
    prisma.subscription.findMany.mockResolvedValue([
      { id: 'sub-self', userId: 42n },
      { id: 'sub-2', userId: 43n },
    ]);

    await expect(service.activeRecipients('workflow-1')).resolves.toEqual([
      { subscriptionId: 'sub-2', userId: 43n },
    ]);
  });

  it('cancels the unsubscribed user’s active send', async () => {
    const { service, prisma } = createService();
    prisma.subscription.findMany.mockResolvedValue([
      { id: 'sub-1', userId: 43n, status: 'ACTIVE' },
    ]);
    prisma.delivery.findMany.mockResolvedValue([
      { id: 'delivery-1', status: 'SCHEDULED', chatId: '43', externalMessageId: null },
    ]);

    await expect(service.syncVoters('workflow-1', new Map())).resolves.toEqual({
      added: 0,
      removed: 1,
      reactivated: 0,
    });

    expect(prisma.delivery.updateMany).toHaveBeenCalledWith({
      where: { id: { in: ['delivery-1'] } },
      data: { status: 'UNSUBSCRIBED' },
    });
    expect(prisma.executionTask.updateMany).toHaveBeenCalledWith({
      where: { deliveryId: { in: ['delivery-1'] } },
      data: { status: 'CANCELLED' },
    });
    expect(prisma.subscription.update).toHaveBeenCalledWith({
      where: { id: 'sub-1' },
      data: { status: 'UNSUBSCRIBED' },
    });
  });

  it('marks an already delivered user as DONE_UNSUBSCRIBED', async () => {
    const { service, prisma } = createService();
    prisma.subscription.findMany.mockResolvedValue([
      { id: 'sub-1', userId: 43n, status: 'ACTIVE' },
    ]);
    prisma.delivery.findFirst.mockResolvedValue({ id: 'delivery-2', status: 'DONE' });

    await service.syncVoters('workflow-1', new Map());

    expect(prisma.delivery.update).toHaveBeenCalledWith({
      where: { id: 'delivery-2' },
      data: { status: 'DONE_UNSUBSCRIBED' },
    });
    expect(prisma.subscription.update).toHaveBeenCalledWith({
      where: { id: 'sub-1' },
      data: { status: 'UNSUBSCRIBED' },
    });
  });

  it('cancels the active sends and opts the user out with .uncible', async () => {
    const { service, prisma } = createService();
    prisma.subscription.findUnique.mockResolvedValue({ id: 'sub-1', status: 'ACTIVE' });
    prisma.delivery.findMany.mockResolvedValue([{ id: 'delivery-1', status: 'PENDING' }]);

    await expect(service.markOptOut(42n, 'workflow-1')).resolves.toBe(true);

    expect(prisma.subscription.update).toHaveBeenCalledWith({
      where: { id: 'sub-1' },
      data: { status: 'OPT_OUT' },
    });
  });

  it('deletes the workflow, subscribers, deliveries and tasks', async () => {
    const { service, prisma } = createService();
    prisma.subscription.findMany.mockResolvedValue([{ id: 'sub-1' }]);

    await service.deleteWorkflowData('workflow-1', 'ref');

    expect(prisma.user.updateMany).toHaveBeenCalledWith({
      where: { currentReminderRef: 'ref' },
      data: { currentReminderRef: null },
    });
    expect(prisma.executionTask.deleteMany).toHaveBeenCalledWith({
      where: { subscriptionId: { in: ['sub-1'] } },
    });
    expect(prisma.delivery.deleteMany).toHaveBeenCalledWith({
      where: { subscriptionId: { in: ['sub-1'] } },
    });
    expect(prisma.subscription.deleteMany).toHaveBeenCalledWith({
      where: { workflowId: 'workflow-1' },
    });
    expect(prisma.workflow.delete).toHaveBeenCalledWith({ where: { id: 'workflow-1' } });
  });

  it('marks voters as RESPONDED and targets only the remaining non-voters', async () => {
    const { service, prisma } = createService();
    prisma.subscription.findMany.mockResolvedValue([
      { id: 'sub-43', userId: 43n, status: 'ACTIVE' },
      { id: 'sub-44', userId: 44n, status: 'ACTIVE' },
      { id: 'sub-45', userId: 45n, status: 'ACTIVE' },
    ]);
    const audience = new Map([
      ['43', { userId: 43n, displayName: 'Alice', username: 'alice' }],
      ['44', { userId: 44n, displayName: 'Bob', username: null }],
      ['46', { userId: 46n, displayName: 'Carol', username: 'carol' }],
    ]);
    const voters = new Map([['44', { displayName: 'Bob', username: null }]]);

    await expect(
      service.syncNonVoters('workflow-1', audience, voters),
    ).resolves.toEqual({ added: 1, removed: 1, reactivated: 0, responded: 1 });

    expect(prisma.subscription.update).toHaveBeenCalledWith({
      where: { id: 'sub-44' },
      data: { status: 'RESPONDED' },
    });
    expect(prisma.subscription.update).toHaveBeenCalledWith({
      where: { id: 'sub-45' },
      data: { status: 'UNSUBSCRIBED' },
    });
    expect(prisma.subscription.create).toHaveBeenCalledWith({
      data: { userId: 46n, workflowId: 'workflow-1', status: 'ACTIVE' },
    });
  });

  it('reactivates a voter who becomes a non-voter again', async () => {
    const { service, prisma } = createService();
    prisma.subscription.findMany.mockResolvedValue([
      { id: 'sub-43', userId: 43n, status: 'RESPONDED' },
    ]);
    prisma.subscription.findUnique.mockResolvedValue({
      id: 'sub-43',
      status: 'RESPONDED',
    });
    const audience = new Map([
      ['43', { userId: 43n, displayName: 'Alice', username: 'alice' }],
    ]);

    await expect(
      service.syncNonVoters('workflow-1', audience, new Map()),
    ).resolves.toEqual({ added: 0, removed: 0, reactivated: 1, responded: 0 });

    expect(prisma.subscription.update).toHaveBeenCalledWith({
      where: { id: 'sub-43' },
      data: { status: 'ACTIVE' },
    });
  });

  it('does not mark leavers when the audience is incomplete', async () => {
    const { service, prisma } = createService();
    prisma.subscription.findMany.mockResolvedValue([
      { id: 'sub-45', userId: 45n, status: 'ACTIVE' },
    ]);

    await expect(
      service.syncNonVoters('workflow-1', new Map(), new Map(), {
        markRemoved: false,
      }),
    ).resolves.toEqual({ added: 0, removed: 0, reactivated: 0, responded: 0 });

    expect(prisma.subscription.update).not.toHaveBeenCalled();
  });
});
