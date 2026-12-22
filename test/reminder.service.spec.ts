import { Api } from 'teleproto';
import type { NewMessageEvent } from 'teleproto/events';
import type { PollAudienceService } from '../src/poll/poll-audience.service';
import type { PrismaService } from '../src/prisma/prisma.service';
import type { ExecutionService } from '../src/queue/execution.service';
import { ReminderService } from '../src/reminder/reminder.service';
import type { TelegramClientService } from '../src/telegram/telegram-client.service';

const OPTION_BYTES = Buffer.from([1, 2, 3]);
const EXT_REF = `777:${OPTION_BYTES.toString('base64')}`;

function createEvent(): NewMessageEvent {
  const media = Object.create(Api.MessageMediaPoll.prototype) as Api.MessageMediaPoll;
  Object.assign(media, {
    poll: {
      id: { toString: () => '777' },
      answers: [{ option: OPTION_BYTES, text: { text: 'Oui' } }],
    },
  });

  return {
    message: {
      id: 10,
      chatId: { toString: () => '12345' },
      replyTo: { pollOption: OPTION_BYTES },
      getReplyMessage: async () => ({ id: 99, media }),
    },
  } as unknown as NewMessageEvent;
}

const stepPayload = {
  send: true,
  text: 'Rappel important',
  replyToOption: true,
  chatId: '12345',
  pollMessageId: 99,
};

function createService() {
  const prisma = {
    trigger: { findUnique: jest.fn(), update: jest.fn(), findFirst: jest.fn() },
    workflow: {
      create: jest.fn().mockResolvedValue({ id: 'workflow-1' }),
      delete: jest.fn(),
    },
    workflowStep: {
      findFirstOrThrow: jest.fn().mockResolvedValue({ id: 'step-1', configPayload: stepPayload }),
      findFirst: jest.fn().mockResolvedValue({ id: 'step-1', configPayload: stepPayload }),
      update: jest.fn(),
    },
    user: {
      upsert: jest.fn(),
      findUnique: jest.fn().mockResolvedValue(null),
      findMany: jest.fn().mockResolvedValue([]),
      update: jest.fn(),
      updateMany: jest.fn(),
    },
    subscription: {
      upsert: jest.fn(),
      findUnique: jest.fn().mockResolvedValue({ id: 'sub-1' }),
      findMany: jest.fn().mockResolvedValue([]),
      update: jest.fn(),
      deleteMany: jest.fn(),
    },
    delivery: {
      create: jest.fn(),
      findFirst: jest.fn().mockResolvedValue(null),
      findMany: jest.fn().mockResolvedValue([]),
      updateMany: jest.fn(),
      update: jest.fn(),
      deleteMany: jest.fn(),
    },
    executionTask: {
      findMany: jest.fn().mockResolvedValue([]),
      updateMany: jest.fn(),
      create: jest.fn(),
      upsert: jest.fn().mockResolvedValue({ id: 'task-1' }),
      findFirst: jest.fn().mockResolvedValue(null),
      deleteMany: jest.fn(),
    },
    $transaction: jest.fn().mockResolvedValue([]),
  };
  const telegram = {
    sendMessage: jest.fn().mockResolvedValue({ id: 55 }),
    deleteScheduledMessage: jest.fn().mockResolvedValue(undefined),
    getScheduledMessage: jest.fn().mockResolvedValue(null),
    getDisplayName: jest.fn().mockResolvedValue(null),
    getProfile: jest.fn().mockResolvedValue(null),
    getSelfId: jest.fn().mockResolvedValue(null),
  };
  const audience = {
    ensureSubscriber: jest.fn().mockResolvedValue({ created: true, reactivated: false }),
    cancelActive: jest.fn().mockResolvedValue(0),
    cancelWorkflowActive: jest.fn().mockResolvedValue(0),
    activeRecipients: jest.fn().mockResolvedValue([]),
    markOptOut: jest.fn().mockResolvedValue(true),
    deleteWorkflowData: jest.fn().mockResolvedValue(undefined),
    syncVoters: jest.fn(),
  };
  const execution = { execute: jest.fn().mockResolvedValue(undefined) };

  const service = new ReminderService(
    prisma as unknown as PrismaService,
    telegram as unknown as TelegramClientService,
    audience as unknown as PollAudienceService,
    execution as unknown as ExecutionService,
  );

  return { service, prisma, telegram, audience, execution };
}

describe('ReminderService', () => {
  it('selects a poll option and stores its reference', async () => {
    const { service, prisma, audience } = createService();
    prisma.trigger.findUnique.mockResolvedValue(null);

    await expect(service.selectFromReply(42n, createEvent())).resolves.toBe(
      'Rappel sélectionné : Oui',
    );

    expect(prisma.workflow.create).toHaveBeenCalledWith({
      data: {
        nom: 'Rappel - Oui',
        triggers: { create: { triggerType: 'POLL_OPTION', extRef: EXT_REF } },
        steps: {
          create: {
            stepOrder: 1,
            actionType: 'SEND_MESSAGE',
            configPayload: {
              send: false,
              text: '',
              replyToOption: true,
              chatId: '12345',
              pollMessageId: 99,
            },
          },
        },
      },
    });
    expect(audience.ensureSubscriber).toHaveBeenCalledWith(42n, 'workflow-1', {
      currentReminderRef: EXT_REF,
      displayName: null,
      username: null,
    });
  });

  it('reuses the workflow when the option is already tracked', async () => {
    const { service, prisma, audience } = createService();
    prisma.trigger.findUnique.mockResolvedValue({
      id: 'trigger-1',
      workflowId: 'existing',
      isActive: true,
    });

    await service.selectFromReply(42n, createEvent());

    expect(prisma.workflow.create).not.toHaveBeenCalled();
    expect(audience.ensureSubscriber).toHaveBeenCalledWith(42n, 'existing', {
      currentReminderRef: EXT_REF,
      displayName: null,
      username: null,
    });
  });

  it('rejects a command that is not a reply to a poll option', async () => {
    const { service } = createService();

    await expect(service.selectFromReply(42n, {} as NewMessageEvent)).rejects.toThrow(
      'Répondez à une option de sondage avec .rappel.',
    );
  });

  it('forgets the current reminder and cancels its active sends', async () => {
    const { service, prisma, audience } = createService();
    prisma.user.findUnique.mockResolvedValue(createUser());
    prisma.trigger.findFirst.mockResolvedValue(createCurrentTrigger());

    await expect(service.forget(42n)).resolves.toBe('Rappel oublié : Rappel - Oui');

    expect(audience.cancelWorkflowActive).toHaveBeenCalledWith('workflow-1', 'CANCELLED');
    expect(prisma.user.update).toHaveBeenCalledWith({
      where: { idTelegram: 42n },
      data: { currentReminderRef: null },
    });
  });

  it('deletes all data linked to the current reminder', async () => {
    const { service, prisma, audience } = createService();
    prisma.user.findUnique.mockResolvedValue(createUser());
    prisma.trigger.findUnique.mockResolvedValue({
      id: 'trigger-1',
      workflowId: 'workflow-1',
      status: 'EN_ATTENTE',
      workflow: { nom: 'Rappel - Oui' },
    });

    await expect(service.delete(42n)).resolves.toBe(
      'Rappel supprimé définitivement : Rappel - Oui',
    );

    expect(audience.deleteWorkflowData).toHaveBeenCalledWith('workflow-1', EXT_REF);
  });

  it('reports when there is no current reminder to delete', async () => {
    const { service } = createService();

    await expect(service.delete(42n)).resolves.toContain('Aucun rappel courant');
  });

  it('blocks immediate sends during the anti-spam cooldown', async () => {
    const { service, prisma, execution } = createService();
    prisma.user.findUnique.mockResolvedValue({
      currentReminderRef: EXT_REF,
      lastImmediateSendAt: new Date(),
    });

    await expect(service.send(42n)).resolves.toContain('patientez encore');
    expect(execution.execute).not.toHaveBeenCalled();
  });

  it('sends a DM to every active recipient except the session user', async () => {
    const { service, prisma, audience, execution } = createService();
    prisma.user.findUnique.mockResolvedValue(createUser());
    prisma.trigger.findFirst.mockResolvedValue(createCurrentTrigger());
    audience.activeRecipients.mockResolvedValue([{ subscriptionId: 'sub-2', userId: 43n }]);

    await expect(service.send(42n)).resolves.toBe('Rappel en cours d’envoi.');

    expect(prisma.delivery.create).toHaveBeenCalledWith({
      data: expect.objectContaining({
        userId: 43n,
        triggerId: 'trigger-1',
        subscriptionId: 'sub-2',
        stepId: 'step-1',
        mode: 'IMMEDIATE',
        status: 'PENDING',
        chatId: '43',
      }),
    });

    expect(audience.cancelWorkflowActive).toHaveBeenCalledWith('workflow-1', 'CANCELLED');
    const created = prisma.executionTask.create.mock.calls[0][0].data;
    expect(created.subscriptionId).toBe('sub-2');
    expect(execution.execute).toHaveBeenCalledWith(created.id);
    expect(prisma.user.update).toHaveBeenCalledWith({
      where: { idTelegram: 42n },
      data: { lastImmediateSendAt: expect.any(Date) },
    });
  });

  it('does not create deliveries when there is no recipient', async () => {
    const { service, prisma, audience, execution } = createService();
    prisma.user.findUnique.mockResolvedValue(createUser());
    prisma.trigger.findFirst.mockResolvedValue(createCurrentTrigger());
    audience.activeRecipients.mockResolvedValue([]);

    await expect(service.send(42n)).resolves.toContain('Aucun destinataire');
    expect(prisma.delivery.create).not.toHaveBeenCalled();
    expect(execution.execute).not.toHaveBeenCalled();
  });

  it('schedules one internal delivery per recipient', async () => {
    const { service, prisma, telegram, audience, execution } = createService();
    prisma.user.findUnique.mockResolvedValue(createUser());
    prisma.trigger.findFirst.mockResolvedValue(createCurrentTrigger());
    audience.activeRecipients.mockResolvedValue([{ subscriptionId: 'sub-2', userId: 43n }]);
    const runAt = new Date(Date.now() + 3_600_000);

    await expect(service.plan(42n, runAt)).resolves.toContain('1 destinataire(s)');

    expect(audience.cancelWorkflowActive).toHaveBeenCalledWith('workflow-1', 'CANCELLED');
    expect(telegram.sendMessage).not.toHaveBeenCalled();
    expect(prisma.delivery.create).toHaveBeenCalledWith({
      data: expect.objectContaining({
        userId: 43n,
        triggerId: 'trigger-1',
        subscriptionId: 'sub-2',
        stepId: 'step-1',
        mode: 'SCHEDULED',
        status: 'SCHEDULED',
        chatId: '43',
        scheduledFor: runAt,
      }),
    });
    expect(execution.execute).not.toHaveBeenCalled();
  });

  it('rejects a planification date in the past', async () => {
    const { service } = createService();

    await expect(service.plan(42n, new Date(Date.now() - 1000))).rejects.toThrow(
      'La date de planification doit être au moins 1 minute dans le futur.',
    );
  });

  it('reports the current pointer status and the per-user delivery overview', async () => {
    const { service, prisma } = createService();
    prisma.user.findUnique.mockResolvedValue(createUser());
    prisma.trigger.findFirst.mockResolvedValue(createCurrentTrigger());
    prisma.delivery.findFirst
      .mockResolvedValueOnce({
        status: 'SCHEDULED',
        scheduledFor: new Date('2026-11-01T10:00:00Z'),
        updatedAt: new Date('2026-10-20T09:00:00Z'),
        createdAt: new Date('2026-10-20T09:00:00Z'),
      })
      .mockResolvedValueOnce({
        status: 'DONE',
        sentAt: new Date('2026-10-20T10:00:00Z'),
        updatedAt: new Date('2026-10-20T10:00:00Z'),
        createdAt: new Date('2026-10-20T09:00:00Z'),
      });
    prisma.subscription.findMany.mockResolvedValue([
      {
        id: 'sub-1',
        userId: 42n,
        status: 'ACTIVE',
        user: { username: 'alice', displayName: 'Alice Martin' },
        deliveries: [
          {
            status: 'DONE',
            sentAt: new Date('2026-10-20T10:00:00Z'),
            createdAt: new Date('2026-10-20T09:00:00Z'),
            updatedAt: new Date('2026-10-20T10:00:00Z'),
          },
        ],
      },
      {
        id: 'sub-2',
        userId: 43n,
        status: 'ACTIVE',
        user: { username: null, displayName: null },
        deliveries: [],
      },
      {
        id: 'sub-3',
        userId: 44n,
        status: 'UNSUBSCRIBED',
        user: { username: 'bob', displayName: 'Bob Durand' },
        deliveries: [
          {
            status: 'DONE',
            sentAt: new Date('2026-10-20T11:00:00Z'),
            createdAt: new Date('2026-10-20T09:00:00Z'),
            updatedAt: new Date('2026-10-20T11:00:00Z'),
          },
        ],
      },
      {
        id: 'sub-4',
        userId: 45n,
        status: 'UNSUBSCRIBED',
        user: { username: null, displayName: null },
        deliveries: [],
      },
    ]);
    const { text: status } = await service.status(42n);

    expect(status).toContain('Rappel courant : Rappel - Oui');
    expect(status).toContain('Message : « Rappel important »');
    expect(status).toContain("État de l'option : EN_ATTENTE");
    expect(status).toContain('Prochain envoi : 2026-11-01T10:00:00.000Z');
    expect(status).toContain('Dernier envoi : DONE (2026-10-20T10:00:00.000Z)');
    expect(status).toContain('Envois des utilisateurs (4) :');
    expect(status).toContain(
      'DONE: 1 · SCHEDULED: 0 · FAILED: 0 · EN_COURS: 0 · EN_ATTENTE: 1 · UNSUBSCRIBED: 1 · DONE_UNSUBSCRIBED: 1 · ANNULÉ: 0',
    );
    expect(status).toContain('@alice — DONE (2026-10-20T10:00:00.000Z)');
    expect(status).toContain('43 — EN_ATTENTE');
    expect(status).toContain('@bob — DONE_UNSUBSCRIBED (2026-10-20T11:00:00.000Z)');
    expect(status).toContain('45 — UNSUBSCRIBED');
  });

  it('sorts the overview by subscription date and links user names', async () => {
    const { service, prisma } = createService();
    prisma.user.findUnique.mockResolvedValue(createUser());
    prisma.trigger.findFirst.mockResolvedValue(createCurrentTrigger());
    prisma.subscription.findMany.mockResolvedValue([
      {
        id: 'sub-late',
        userId: 43n,
        status: 'ACTIVE',
        createdAt: new Date('2026-10-20T12:00:00Z'),
        user: { idTelegram: 43n, username: null, displayName: 'Tardif' },
        deliveries: [],
      },
      {
        id: 'sub-early',
        userId: 44n,
        status: 'ACTIVE',
        createdAt: new Date('2026-10-20T08:00:00Z'),
        user: { idTelegram: 44n, username: 'bob', displayName: 'Précoce' },
        deliveries: [],
      },
    ]);

    const reply = await service.status(42n);

    expect(reply.text.indexOf('Précoce')).toBeLessThan(reply.text.indexOf('Tardif'));
    expect(reply.entities).toEqual([
      expect.objectContaining({
        offset: reply.text.indexOf('@bob'),
        length: '@bob'.length,
        url: 'https://t.me/bob',
      }),
      expect.objectContaining({
        offset: reply.text.indexOf('Tardif'),
        length: 'Tardif'.length,
        url: 'tg://user?id=43',
      }),
    ]);
  });

  it('excludes the session user from the delivery overview', async () => {
    const { service, prisma, telegram } = createService();
    telegram.getSelfId.mockResolvedValue('42');
    prisma.user.findUnique.mockResolvedValue(createUser());
    prisma.trigger.findFirst.mockResolvedValue(createCurrentTrigger());
    const sentAt = new Date('2026-10-20T10:00:00Z');
    const delivery = { status: 'DONE', sentAt, updatedAt: sentAt, createdAt: sentAt };
    prisma.delivery.findFirst
      .mockResolvedValueOnce(null)
      .mockResolvedValueOnce(delivery);
    prisma.subscription.findMany.mockResolvedValue([
      {
        id: 'sub-1',
        userId: 42n,
        status: 'ACTIVE',
        user: { username: 'alice', displayName: 'Alice Martin' },
        deliveries: [delivery],
      },
      {
        id: 'sub-2',
        userId: 43n,
        status: 'ACTIVE',
        user: { username: 'fanny', displayName: 'Fanny Le Nué' },
        deliveries: [delivery],
      },
    ]);

    const { text: status } = await service.status(42n);

    expect(status).not.toContain('Alice Martin');
    expect(status).toContain('Envois des utilisateurs (1)');
    expect(status).toContain('@fanny — DONE');
  });

  it('lists users with their reminder and internal delivery status', async () => {
    const { service, prisma } = createService();
    prisma.user.findMany.mockResolvedValue([
      {
        idTelegram: 42n,
        username: 'alice',
        createdAt: new Date('2026-10-20T08:00:00Z'),
        currentReminderRef: EXT_REF,
        subscriptions: [
          {
            status: 'ACTIVE',
            createdAt: new Date('2026-10-20T08:00:00Z'),
            workflow: { nom: 'Rappel - Oui', triggers: [{ id: 'trigger-1', extRef: EXT_REF }] },
            deliveries: [
              {
                status: 'DONE',
                sentAt: new Date('2026-10-20T10:00:00Z'),
                createdAt: new Date('2026-10-20T09:00:00Z'),
                updatedAt: new Date('2026-10-20T10:00:00Z'),
              },
            ],
          },
        ],
      },
      {
        idTelegram: 43n,
        username: null,
        createdAt: new Date('2026-10-21T08:00:00Z'),
        currentReminderRef: null,
        subscriptions: [],
      },
    ]);

    const { text: users } = await service.users();

    expect(users).toContain('@alice — Rappel - Oui — DONE (2026-10-20T10:00:00.000Z)');
    expect(users).toContain('#43 — aucun rappel — aucun envoi');
  });

  it('links each user name to their Telegram profile', async () => {
    const { service, prisma } = createService();
    prisma.user.findMany.mockResolvedValue([
      {
        idTelegram: 42n,
        username: 'alice',
        displayName: 'Alice Martin',
        createdAt: new Date('2026-10-20T08:00:00Z'),
        currentReminderRef: null,
        subscriptions: [],
      },
      {
        idTelegram: 43n,
        username: null,
        displayName: 'Bob Durand',
        createdAt: new Date('2026-10-21T08:00:00Z'),
        currentReminderRef: null,
        subscriptions: [],
      },
    ]);

    const reply = await service.users();

    // @username prioritaire, sinon repli sur le lien par identifiant.
    expect(reply.entities).toEqual([
      {
        className: 'MessageEntityTextUrl',
        offset: 0,
        length: '@alice'.length,
        url: 'https://t.me/alice',
      },
      {
        className: 'MessageEntityTextUrl',
        offset: reply.text.indexOf('Bob Durand'),
        length: 'Bob Durand'.length,
        url: 'tg://user?id=43',
      },
    ]);
  });

  it('resolves and caches a missing public username before linking', async () => {
    const { service, prisma, telegram } = createService();
    prisma.user.findUnique.mockResolvedValue(createUser());
    prisma.trigger.findFirst.mockResolvedValue(createCurrentTrigger());
    prisma.subscription.findMany.mockResolvedValue([
      {
        id: 'sub-1',
        userId: 43n,
        status: 'ACTIVE',
        createdAt: new Date('2026-10-20T08:00:00Z'),
        user: { idTelegram: 43n, username: null, displayName: 'Fanny Le Nué' },
        deliveries: [],
      },
    ]);
    telegram.getProfile.mockResolvedValue({
      displayName: 'Fanny Le Nué',
      username: 'fanny',
    });

    const reply = await service.status(42n);

    expect(prisma.user.update).toHaveBeenCalledWith({
      where: { idTelegram: 43n },
      data: { displayName: 'Fanny Le Nué', username: 'fanny' },
    });
    expect(reply.entities).toEqual([
      expect.objectContaining({ url: 'https://t.me/fanny' }),
    ]);
  });

  it('lists users ordered by subscription date', async () => {
    const { service, prisma } = createService();
    const workflow = { nom: 'Rappel - Oui', triggers: [{ id: 'trigger-1', extRef: EXT_REF }] };
    prisma.user.findMany.mockResolvedValue([
      {
        idTelegram: 42n,
        username: null,
        displayName: 'Second',
        createdAt: new Date('2026-10-01T00:00:00Z'),
        currentReminderRef: EXT_REF,
        subscriptions: [
          { status: 'ACTIVE', createdAt: new Date('2026-10-20T00:00:00Z'), workflow, deliveries: [] },
        ],
      },
      {
        idTelegram: 43n,
        username: null,
        displayName: 'Premier',
        createdAt: new Date('2026-10-02T00:00:00Z'),
        currentReminderRef: EXT_REF,
        subscriptions: [
          { status: 'ACTIVE', createdAt: new Date('2026-10-10T00:00:00Z'), workflow, deliveries: [] },
        ],
      },
    ]);

    const { text } = await service.users();

    expect(text.indexOf('Premier')).toBeLessThan(text.indexOf('Second'));
  });

  it('unsubscribes only the authoring user with .uncible', async () => {
    const { service, prisma, audience } = createService();
    prisma.trigger.findUnique.mockResolvedValue({ id: 'trigger-1', workflowId: 'workflow-1' });
    prisma.user.findUnique.mockResolvedValue(createUser());

    await expect(service.removeFromReply(42n, createEvent())).resolves.toBe(
      'Rappel supprimé : Oui',
    );

    expect(audience.markOptOut).toHaveBeenCalledWith(42n, 'workflow-1');
    expect(prisma.trigger.update).not.toHaveBeenCalled();
    expect(prisma.user.update).toHaveBeenCalledWith({
      where: { idTelegram: 42n },
      data: { currentReminderRef: null },
    });
  });

  it('displays the option state in .rappel status', async () => {
    const { service, prisma } = createService();
    prisma.user.findUnique.mockResolvedValue(createUser());
    prisma.trigger.findFirst.mockResolvedValue(createCurrentTrigger('EN_COURS'));

    const { text: status } = await service.status(42n);

    expect(status).toContain("État de l'option : EN_COURS");
  });

  it('sets the option state independently', async () => {
    const { service, prisma } = createService();
    prisma.user.findUnique.mockResolvedValue(createUser());
    prisma.trigger.findFirst.mockResolvedValue(createCurrentTrigger('EN_ATTENTE'));

    const result = await service.setOptionStatus(42n, 'open');

    expect(result).toContain('État inconnu : open');
    expect(prisma.trigger.update).not.toHaveBeenCalled();

    const updated = await service.setOptionStatus(42n, 'ferme');
    expect(updated).toContain("État de l'option : EN_ATTENTE → FERME");
    expect(prisma.trigger.update).toHaveBeenCalledWith({
      where: { id: 'trigger-1' },
      data: { status: 'FERME' },
    });
  });

  it('notifies pending recipients when the option switches to EN_COURS', async () => {
    const { service, prisma, telegram, audience } = createService();
    prisma.user.findUnique.mockResolvedValue(createUser());
    prisma.trigger.findFirst.mockResolvedValue(createCurrentTrigger('SCHEDULED'));
    prisma.workflowStep.findFirst.mockResolvedValue({
      id: 'step-1',
      configPayload: stepPayload,
    });
    audience.activeRecipients.mockResolvedValue([
      { subscriptionId: 'sub-2', userId: 43n },
      { subscriptionId: 'sub-3', userId: 44n },
    ]);
    prisma.delivery.findMany.mockResolvedValue([{ subscriptionId: 'sub-2' }]);

    const result = await service.setOptionStatus(42n, 'en_cours');

    expect(prisma.trigger.update).toHaveBeenCalledWith({
      where: { id: 'trigger-1' },
      data: { status: 'EN_COURS' },
    });
    expect(telegram.sendMessage).toHaveBeenCalledTimes(1);
    expect(telegram.sendMessage).toHaveBeenCalledWith('44', 'Rappel important');
    expect(result).toContain('En attente prévenu(s) : 1/1.');
  });

  it('does not notify again when the option is already EN_COURS', async () => {
    const { service, prisma, telegram } = createService();
    prisma.user.findUnique.mockResolvedValue(createUser());
    prisma.trigger.findFirst.mockResolvedValue(createCurrentTrigger('EN_COURS'));

    await service.setOptionStatus(42n, 'en_cours');

    expect(telegram.sendMessage).not.toHaveBeenCalled();
  });

  it('explains that no reminder is selected', async () => {
    const { service } = createService();

    await expect(service.status(42n)).resolves.toMatchObject({
      text: expect.stringContaining('Aucun rappel courant'),
    });
  });
});

function createUser() {
  return { currentReminderRef: EXT_REF, lastImmediateSendAt: null };
}

function createCurrentTrigger(status = 'EN_ATTENTE') {
  return {
    id: 'trigger-1',
    workflowId: 'workflow-1',
    extRef: EXT_REF,
    status,
    workflow: { nom: 'Rappel - Oui' },
  };
}
