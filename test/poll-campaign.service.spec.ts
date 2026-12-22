import { Api } from 'teleproto';
import bigInt from 'big-integer';
import type { NewMessageEvent } from 'teleproto/events';
import { PollCampaignService } from '../src/poll/poll-campaign.service';
import type { PollAudienceService } from '../src/poll/poll-audience.service';
import type { PrismaService } from '../src/prisma/prisma.service';
import type { TelegramClientService } from '../src/telegram/telegram-client.service';

const OPTION_YES = Buffer.from([1, 2, 3]);
const OPTION_NO = Buffer.from([4, 5, 6]);
const OPTIONS = [
  { optionBase64: OPTION_YES.toString('base64'), text: 'Oui' },
  { optionBase64: OPTION_NO.toString('base64'), text: 'Non' },
];

const PAYLOAD = {
  send: false,
  text: 'Merci de voter',
  chatId: '-100123',
  pollMessageId: 99,
  pollId: '777',
  question: 'Question ?',
  options: OPTIONS,
  messageLink: 'https://t.me/c/456/99',
  publicVoters: true,
  multipleChoice: false,
  quiz: false,
};

function pollMessage(options: {
  publicVoters?: boolean;
  peerId?: Api.TypePeer;
} = {}) {
  const poll = new Api.Poll({
    id: bigInt(777),
    question: new Api.TextWithEntities({ text: 'Question ?', entities: [] }),
    answers: OPTIONS.map(
      (option, index) =>
        new Api.PollAnswer({
          text: new Api.TextWithEntities({ text: option.text, entities: [] }),
          option: index === 0 ? OPTION_YES : OPTION_NO,
        }),
    ),
    publicVoters: options.publicVoters ?? true,
    hash: bigInt(0),
  });
  return {
    id: 99,
    chatId: bigInt(-100123),
    peerId: options.peerId ?? new Api.PeerChannel({ channelId: bigInt(456) }),
    media: new Api.MessageMediaPoll({
      poll,
      results: new Api.PollResults({}),
    }),
  };
}

function eventFor(message = pollMessage()): NewMessageEvent {
  return {
    message: {
      replyTo: {},
      getReplyMessage: async () => message,
    },
  } as unknown as NewMessageEvent;
}

function createService() {
  const prisma = {
    trigger: {
      findUnique: jest.fn().mockResolvedValue(null),
      findFirst: jest.fn(),
      findMany: jest.fn().mockResolvedValue([]),
      update: jest.fn().mockResolvedValue({}),
    },
    workflow: {
      create: jest.fn().mockResolvedValue({ id: 'workflow-1' }),
      delete: jest.fn(),
    },
    workflowStep: { update: jest.fn().mockResolvedValue({}) },
    user: {
      findUnique: jest.fn(),
      upsert: jest.fn().mockResolvedValue({}),
      updateMany: jest.fn().mockResolvedValue({}),
    },
    subscription: {
      findMany: jest.fn().mockResolvedValue([]),
      findUnique: jest.fn().mockResolvedValue(null),
      count: jest.fn().mockResolvedValue(0),
      update: jest.fn(),
      create: jest.fn(),
      deleteMany: jest.fn(),
    },
    delivery: {
      findMany: jest.fn().mockResolvedValue([]),
      findFirst: jest.fn().mockResolvedValue(null),
      count: jest.fn().mockResolvedValue(0),
      create: jest.fn().mockResolvedValue({}),
      update: jest.fn(),
      updateMany: jest.fn(),
      deleteMany: jest.fn(),
    },
    executionTask: {
      create: jest.fn().mockResolvedValue({}),
      updateMany: jest.fn(),
      deleteMany: jest.fn(),
    },
    campaignRun: {
      create: jest.fn().mockResolvedValue({ id: 'run-1' }),
      findFirst: jest.fn().mockResolvedValue(null),
      findMany: jest.fn().mockResolvedValue([]),
      update: jest.fn(),
      updateMany: jest.fn(),
    },
    $transaction: jest.fn().mockResolvedValue([]),
  };
  const telegram = {
    buildMessageLink: jest.fn().mockResolvedValue('https://t.me/c/456/99'),
    getPollMessage: jest.fn().mockResolvedValue(pollMessage()),
    getChatAudience: jest.fn().mockResolvedValue({
      members: new Map([
        ['43', { userId: 43n, displayName: 'Alice', username: 'alice' }],
        ['44', { userId: 44n, displayName: 'Bob', username: null }],
        ['45', { userId: 45n, displayName: 'Carol', username: 'carol' }],
      ]),
      complete: true,
      total: 3,
    }),
    getPollVotersAll: jest.fn().mockResolvedValue(
      new Map([['45', { displayName: 'Carol', username: 'carol' }]]),
    ),
    sendMessage: jest.fn(),
  };
  const audience = {
    syncNonVoters: jest.fn().mockResolvedValue({
      added: 0,
      removed: 0,
      reactivated: 0,
      responded: 0,
    }),
    activeRecipients: jest.fn().mockResolvedValue([]),
    cancelWorkflowActive: jest.fn().mockResolvedValue(0),
    deleteWorkflowData: jest.fn().mockResolvedValue(undefined),
  };

  const service = new PollCampaignService(
    prisma as unknown as PrismaService,
    telegram as unknown as TelegramClientService,
    audience as unknown as PollAudienceService,
  );
  return { service, prisma, telegram, audience };
}

function campaignContext() {
  return {
    id: 'trigger-1',
    workflowId: 'workflow-1',
    extRef: '777',
    status: 'EN_ATTENTE',
    isActive: true,
    workflow: {
      steps: [
        {
          id: 'step-1',
          actionType: 'SEND_MESSAGE',
          configPayload: PAYLOAD,
        },
      ],
    },
  };
}

describe('PollCampaignService', () => {
  it('creates a campaign from the reply to the poll message', async () => {
    const { service, prisma, telegram } = createService();

    await expect(service.selectFromReply(1n, eventFor())).resolves.toContain(
      'Sondage sélectionné : Question ?',
    );

    expect(telegram.buildMessageLink).toHaveBeenCalledWith('-100123', 99);
    expect(prisma.workflow.create).toHaveBeenCalledWith({
      data: {
        nom: 'Relance - Question ?',
        triggers: {
          create: { triggerType: 'POLL', extRef: '777' },
        },
        steps: {
          create: {
            stepOrder: 1,
            actionType: 'SEND_MESSAGE',
            configPayload: expect.objectContaining({
              send: false,
              text: '',
              chatId: '-100123',
              pollMessageId: 99,
              pollId: '777',
              question: 'Question ?',
              messageLink: 'https://t.me/c/456/99',
              publicVoters: true,
            }),
          },
        },
      },
    });
    expect(prisma.user.upsert).toHaveBeenCalledWith({
      where: { idTelegram: 1n },
      create: { idTelegram: 1n, currentPollRef: '777' },
      update: { currentPollRef: '777' },
    });
  });

  it('rejects an anonymous poll', async () => {
    const { service, prisma } = createService();

    await expect(
      service.selectFromReply(1n, eventFor(pollMessage({ publicVoters: false }))),
    ).rejects.toThrow(/anonyme/);
    expect(prisma.workflow.create).not.toHaveBeenCalled();
  });

  it('rejects a poll posted in a private conversation', async () => {
    const { service } = createService();

    await expect(
      service.selectFromReply(
        1n,
        eventFor(pollMessage({ peerId: new Api.PeerUser({ userId: bigInt(1) }) })),
      ),
    ).rejects.toThrow(/supergroupe ou un canal/);
  });

  it('creates one delivery per non-voter without an existing DONE', async () => {
    const { service, prisma, telegram, audience } = createService();
    prisma.user.findUnique.mockResolvedValue({ currentPollRef: '777' });
    prisma.trigger.findFirst.mockResolvedValue(campaignContext());
    audience.activeRecipients.mockResolvedValue([
      { subscriptionId: 'sub-43', userId: 43n },
      { subscriptionId: 'sub-44', userId: 44n },
    ]);
    prisma.delivery.findMany.mockResolvedValue([
      { subscriptionId: 'sub-43', status: 'DONE' },
      { subscriptionId: 'sub-44', status: 'FAILED' },
    ]);

    await expect(service.send(1n)).resolves.toContain('1 destinataire');

    expect(audience.syncNonVoters).toHaveBeenCalledWith(
      'workflow-1',
      expect.any(Map),
      expect.any(Map),
      { markRemoved: true },
    );
    expect(prisma.campaignRun.create).toHaveBeenCalledWith({
      data: expect.objectContaining({
        workflowId: 'workflow-1',
        triggerId: 'trigger-1',
        status: 'RUNNING',
        targetCount: 1,
        operatorId: 1n,
        messageText: 'Merci de voter',
      }),
    });
    expect(prisma.delivery.create).toHaveBeenCalledTimes(1);
    expect(prisma.delivery.create).toHaveBeenCalledWith({
      data: expect.objectContaining({
        userId: 44n,
        subscriptionId: 'sub-44',
        triggerId: 'trigger-1',
        stepId: 'step-1',
        runId: 'run-1',
        mode: 'IMMEDIATE',
        status: 'PENDING',
        chatId: '44',
      }),
    });
    expect(prisma.executionTask.create).toHaveBeenCalledTimes(1);
    expect(prisma.trigger.update).toHaveBeenCalledWith({
      where: { id: 'trigger-1' },
      data: { status: 'EN_COURS', isActive: true },
    });
    expect(prisma.workflowStep.update).toHaveBeenCalledWith({
      where: { id: 'step-1' },
      data: {
        configPayload: expect.objectContaining({
          send: true,
          messageLink: 'https://t.me/c/456/99',
        }),
      },
    });
    expect(telegram.sendMessage).not.toHaveBeenCalled();
  });

  it('returns early when every non-voter has already received the message', async () => {
    const { service, prisma, audience } = createService();
    prisma.user.findUnique.mockResolvedValue({ currentPollRef: '777' });
    prisma.trigger.findFirst.mockResolvedValue(campaignContext());
    audience.activeRecipients.mockResolvedValue([
      { subscriptionId: 'sub-43', userId: 43n },
    ]);
    prisma.delivery.findMany.mockResolvedValue([
      { subscriptionId: 'sub-43', status: 'DONE' },
    ]);

    await expect(service.send(1n)).resolves.toContain('Aucun non-répondant');
    expect(prisma.campaignRun.create).not.toHaveBeenCalled();
  });

  it('retries only the failed recipients', async () => {
    const { service, prisma, audience } = createService();
    prisma.user.findUnique.mockResolvedValue({ currentPollRef: '777' });
    prisma.trigger.findFirst.mockResolvedValue(campaignContext());
    audience.activeRecipients.mockResolvedValue([
      { subscriptionId: 'sub-43', userId: 43n },
      { subscriptionId: 'sub-44', userId: 44n },
    ]);
    prisma.delivery.findMany.mockResolvedValue([
      { subscriptionId: 'sub-43', status: 'DONE' },
      { subscriptionId: 'sub-44', status: 'FAILED' },
    ]);

    await expect(service.retry(1n)).resolves.toContain('1 destinataire');

    expect(prisma.campaignRun.create).toHaveBeenCalledWith({
      data: expect.objectContaining({ targetCount: 1 }),
    });
    expect(prisma.delivery.create).toHaveBeenCalledTimes(1);
    expect(prisma.delivery.create).toHaveBeenCalledWith({
      data: expect.objectContaining({ subscriptionId: 'sub-44', userId: 44n }),
    });
  });

  it('refuses a new send while a delivery is still active', async () => {
    const { service, prisma } = createService();
    prisma.user.findUnique.mockResolvedValue({ currentPollRef: '777' });
    prisma.trigger.findFirst.mockResolvedValue(campaignContext());
    prisma.delivery.count.mockResolvedValue(1);

    await expect(service.send(1n)).rejects.toThrow(/déjà en cours/);
    expect(prisma.campaignRun.create).not.toHaveBeenCalled();
  });
});
