import { Api } from 'teleproto';
import bigInt from 'big-integer';
import type { PollAudienceService } from '../src/poll/poll-audience.service';
import { PollSyncService } from '../src/poll/poll-sync.service';
import type { PrismaService } from '../src/prisma/prisma.service';
import type { TelegramClientService } from '../src/telegram/telegram-client.service';

const OPTION = Buffer.from([1, 2, 3]);
const EXT_REF = `777:${OPTION.toString('base64')}`;
const VOTERS = new Map([['42', { displayName: 'Alice Martin', username: 'alice' }]]);

function pollMessage(options: { closed?: boolean; publicVoters?: boolean } = {}) {
  const poll = new Api.Poll({
    id: bigInt(777),
    question: new Api.TextWithEntities({ text: 'Question ?', entities: [] }),
    answers: [
      new Api.PollAnswer({
        text: new Api.TextWithEntities({ text: 'Oui', entities: [] }),
        option: OPTION,
      }),
    ],
    publicVoters: options.publicVoters ?? true,
    closed: options.closed ?? false,
    hash: bigInt(0),
  });
  return {
    id: 99,
    chatId: bigInt(-100123),
    peerId: new Api.PeerChannel({ channelId: bigInt(456) }),
    media: new Api.MessageMediaPoll({
      poll,
      results: new Api.PollResults({}),
    }),
  };
}

function createOptionService(
  voters: Map<string, { displayName: string | null; username: string | null }> | null,
) {
  const prisma = {
    trigger: {
      findMany: jest.fn().mockResolvedValue([
        {
          id: 'trigger-1',
          workflowId: 'workflow-1',
          triggerType: 'POLL_OPTION',
          extRef: EXT_REF,
          status: 'EN_ATTENTE',
          workflow: {
            steps: [
              {
                actionType: 'SEND_MESSAGE',
                configPayload: { chatId: '12345', pollMessageId: 99 },
              },
            ],
          },
        },
      ]),
    },
  };
  const telegram = { getPollVoters: jest.fn().mockResolvedValue(voters) };
  const audience = {
    syncVoters: jest.fn().mockResolvedValue({ added: 1, removed: 0, reactivated: 0 }),
  };

  const service = new PollSyncService(
    prisma as unknown as PrismaService,
    telegram as unknown as TelegramClientService,
    audience as unknown as PollAudienceService,
  );
  return { service, prisma, telegram, audience };
}

function createPollService(options: {
  closed?: boolean;
  audienceComplete?: boolean;
  voters?: Map<string, { displayName: string | null; username: string | null }> | null;
} = {}) {
  const prisma = {
    trigger: {
      findMany: jest.fn().mockResolvedValue([
        {
          id: 'trigger-poll',
          workflowId: 'workflow-1',
          triggerType: 'POLL',
          extRef: '777',
          status: 'EN_COURS',
          workflow: {
            steps: [
              {
                actionType: 'SEND_MESSAGE',
                configPayload: {
                  chatId: '12345',
                  pollMessageId: 99,
                  options: [{ optionBase64: OPTION.toString('base64'), text: 'Oui' }],
                },
              },
            ],
          },
        },
      ]),
      update: jest.fn().mockResolvedValue({}),
    },
    campaignRun: {
      findMany: jest.fn().mockResolvedValue([]),
      updateMany: jest.fn().mockResolvedValue({}),
      update: jest.fn().mockResolvedValue({}),
    },
    delivery: {
      findMany: jest.fn().mockResolvedValue([]),
    },
    $transaction: jest.fn().mockResolvedValue([]),
  };
  const audienceMembers = new Map([
    ['42', { userId: 42n, displayName: 'Alice Martin', username: 'alice' }],
  ]);
  const telegram = {
    getPollMessage: jest.fn().mockResolvedValue(pollMessage({ closed: options.closed })),
    getChatAudience: jest.fn().mockResolvedValue({
      members: audienceMembers,
      complete: options.audienceComplete ?? true,
      total: options.audienceComplete === false ? 10 : 1,
    }),
    getPollVotersAll: jest
      .fn()
      .mockResolvedValue(options.voters === undefined ? VOTERS : options.voters),
  };
  const audience = {
    syncNonVoters: jest.fn().mockResolvedValue({
      added: 0,
      removed: 0,
      reactivated: 0,
      responded: 1,
    }),
    cancelWorkflowActive: jest.fn().mockResolvedValue(1),
  };

  const service = new PollSyncService(
    prisma as unknown as PrismaService,
    telegram as unknown as TelegramClientService,
    audience as unknown as PollAudienceService,
  );
  return { service, prisma, telegram, audience, audienceMembers };
}

describe('PollSyncService', () => {
  it('delegates option voter reconciliation to the audience service', async () => {
    const { service, telegram, audience } = createOptionService(VOTERS);

    await service.syncAll();

    expect(telegram.getPollVoters).toHaveBeenCalledWith('12345', 99, OPTION);
    expect(audience.syncVoters).toHaveBeenCalledWith('workflow-1', VOTERS);
  });

  it('does nothing when the option voters are unavailable', async () => {
    const { service, audience } = createOptionService(null);

    await service.syncAll();

    expect(audience.syncVoters).not.toHaveBeenCalled();
  });

  it('reconciles the whole-poll audience and excludes new voters', async () => {
    const { service, telegram, audience, audienceMembers } = createPollService();

    await service.syncAll();

    expect(telegram.getPollVotersAll).toHaveBeenCalledWith('12345', 99, [OPTION]);
    expect(audience.syncNonVoters).toHaveBeenCalledWith(
      'workflow-1',
      audienceMembers,
      VOTERS,
      { markRemoved: true },
    );
  });

  it('does not unsubscribe leavers when the audience is incomplete', async () => {
    const { service, audience, audienceMembers } = createPollService({
      audienceComplete: false,
    });

    await service.syncAll();

    expect(audience.syncNonVoters).toHaveBeenCalledWith(
      'workflow-1',
      audienceMembers,
      VOTERS,
      { markRemoved: false },
    );
  });

  it('stops the campaign and cancels active sends when the poll is closed', async () => {
    const { service, telegram, audience, prisma } = createPollService({ closed: true });

    await service.syncAll();

    expect(telegram.getChatAudience).not.toHaveBeenCalled();
    expect(audience.cancelWorkflowActive).toHaveBeenCalledWith(
      'workflow-1',
      'CANCELLED',
    );
    expect(prisma.trigger.update).toHaveBeenCalledWith({
      where: { id: 'trigger-poll' },
      data: { status: 'FERME' },
    });
    expect(prisma.campaignRun.updateMany).toHaveBeenCalled();
    expect(audience.syncNonVoters).not.toHaveBeenCalled();
  });

  it('does nothing when whole-poll voters are unavailable', async () => {
    const { service, audience } = createPollService({ voters: null });

    await service.syncAll();

    expect(audience.syncNonVoters).not.toHaveBeenCalled();
  });
});
