import { Api } from 'teleproto';
import type { NewMessageEvent } from 'teleproto/events';
import { CommandParser } from '../src/command/command.parser';
import { CommandService, HELP_TEXT } from '../src/command/command.service';
import { GroupCommandHandler } from '../src/command/handlers/group.command-handler';
import { HelpCommandHandler } from '../src/command/handlers/help.command-handler';
import { PollCommandHandler } from '../src/command/handlers/poll.command-handler';
import { ReminderCommandHandler } from '../src/command/handlers/reminder.command-handler';
import { UncibleCommandHandler } from '../src/command/handlers/uncible.command-handler';
import type { PollCampaignService } from '../src/poll/poll-campaign.service';
import type { ReminderService } from '../src/reminder/reminder.service';

describe('CommandParser', () => {
  const parser = new CommandParser();

  it('parses .rappel without arguments', () => {
    expect(parser.parse('.rappel')).toEqual({ name: 'rappel', args: [], rawArgs: '' });
  });

  it('parses reminder message arguments', () => {
    expect(parser.parse('.rappel msg Bonjour tout le monde')).toEqual({
      name: 'rappel',
      args: ['msg', 'Bonjour', 'tout', 'le', 'monde'],
      rawArgs: 'msg Bonjour tout le monde',
    });
  });

  it('preserves multi-line messages and links', () => {
    const text = 'msg Bonjour,\nvoici le lien : https://example.com/a?b=1\nÀ demain !';
    expect(parser.parse(`.rappel ${text}`)).toEqual({
      name: 'rappel',
      args: ['msg', 'Bonjour,', 'voici', 'le', 'lien', ':', 'https://example.com/a?b=1', 'À', 'demain', '!'],
      rawArgs: text,
    });
  });

  it('parses .sondage without arguments', () => {
    expect(parser.parse('.sondage')).toEqual({ name: 'sondage', args: [], rawArgs: '' });
  });

  it('parses .sondage actions', () => {
    expect(parser.parse('.sondage status')).toEqual({
      name: 'sondage',
      args: ['status'],
      rawArgs: 'status',
    });
  });

  it('no longer accepts .option', () => {
    expect(parser.parse('.option 12345 2')).toBeNull();
  });
});

describe('CommandService', () => {
  const createService = () => {
    const reminders = {
      selectFromReply: jest.fn().mockResolvedValue('Rappel sélectionné.'),
      list: jest.fn().mockResolvedValue('Aucun rappel configuré.'),
      selectByIndex: jest.fn().mockResolvedValue('Rappel courant.'),
      removeFromReply: jest.fn().mockResolvedValue('Rappel supprimé.'),
      configureMessage: jest.fn(),
      send: jest.fn(),
      plan: jest.fn(),
      delete: jest.fn().mockResolvedValue('Rappel supprimé définitivement.'),
      setOptionStatus: jest.fn().mockResolvedValue('État de l\'option : EN_COURS'),
    };

    const campaigns = {
      selectFromReply: jest.fn().mockResolvedValue('Sondage sélectionné.'),
      list: jest.fn().mockResolvedValue('Aucune campagne.'),
      selectByIndex: jest.fn().mockResolvedValue('Campagne courante.'),
      configureMessage: jest.fn(),
      send: jest.fn().mockResolvedValue('Relance lancée.'),
      status: jest.fn().mockResolvedValue({ text: 'Statut.' }),
      users: jest.fn().mockResolvedValue({ text: 'Utilisateurs.' }),
      history: jest.fn().mockResolvedValue('Historique.'),
      retry: jest.fn().mockResolvedValue('Reprise lancée.'),
      export: jest.fn().mockResolvedValue({ text: 'Export.', file: { path: '/tmp/a.csv', name: 'a.csv' } }),
      stop: jest.fn().mockResolvedValue('Campagne arrêtée.'),
      delete: jest.fn().mockResolvedValue('Campagne supprimée.'),
    };

    return {
      service: new CommandService(
        new CommandParser(),
        new ReminderCommandHandler(reminders as unknown as ReminderService),
        new PollCommandHandler(campaigns as unknown as PollCampaignService),
        new UncibleCommandHandler(reminders as unknown as ReminderService),
        new GroupCommandHandler(),
        new HelpCommandHandler(),
      ),
      reminders,
      campaigns,
    };
  };

  it('selects the reminder from the reply context', async () => {
    const { service, reminders } = createService();
    const event = { message: { replyTo: { pollOption: Buffer.from([1]) } } } as unknown as NewMessageEvent;

    await expect(service.dispatch('.rappel', 678n, event)).resolves.toBe('Rappel sélectionné.');
    expect(reminders.selectFromReply).toHaveBeenCalledWith(678n, event);
  });

  it('lists reminders when .rappel is not a reply', async () => {
    const { service, reminders } = createService();

    await expect(service.dispatch('.rappel', 678n)).resolves.toBe('Aucun rappel configuré.');
    expect(reminders.list).toHaveBeenCalledWith(678n);
  });

  it('configures the reminder message', async () => {
    const { service, reminders } = createService();

    await expect(service.dispatch('.rappel msg Bonjour', 678n)).resolves.toBe(
      'Message du rappel enregistré.',
    );
    expect(reminders.configureMessage).toHaveBeenCalledWith(678n, 'Bonjour', undefined);
  });

  it('keeps the exact multi-line message when configuring it', async () => {
    const { service, reminders } = createService();
    const message = 'Bonjour,\nvoici le lien : https://example.com\nÀ demain !';

    await expect(service.dispatch(`.rappel msg ${message}`, 678n)).resolves.toBe(
      'Message du rappel enregistré.',
    );
    expect(reminders.configureMessage).toHaveBeenCalledWith(678n, message, undefined);
  });

  it('stores hyperlink entities from the command message', async () => {
    const { service, reminders } = createService();
    const raw = '.rappel msg clique ici https://ex.com fin';
    const entity = new Api.MessageEntityTextUrl({
      offset: raw.indexOf('https://ex.com'),
      length: 'https://ex.com'.length,
      url: 'https://example.com/page',
    });
    const event = {
      message: { id: 1, text: raw, rawText: raw, entities: [entity] },
    } as unknown as NewMessageEvent;

    await service.dispatch(raw, 678n, event);

    expect(reminders.configureMessage).toHaveBeenCalledWith(678n, 'clique ici https://ex.com fin', [
      {
        className: 'MessageEntityTextUrl',
        offset: 'clique ici '.length,
        length: 'https://ex.com'.length,
        url: 'https://example.com/page',
      },
    ]);
  });

  it('uses the raw text so Markdown re-parsing does not shift entity offsets', async () => {
    const { service, reminders } = createService();
    const body = 'des Consignes Nationales ici';
    const raw = `.rappel msg ${body}`;
    // `message.text` renvoie le texte ré-analysé en Markdown (avec **) : ses
    // index ne correspondent plus aux offsets des entités.
    const parsedText = `.rappel msg des **Consignes Nationales** ici`;
    const entity = new Api.MessageEntityTextUrl({
      offset: raw.indexOf('Consignes Nationales'),
      length: 'Consignes Nationales'.length,
      url: 'https://example.com/consignes',
    });
    const event = {
      message: { id: 1, text: parsedText, rawText: raw, entities: [entity] },
    } as unknown as NewMessageEvent;

    // TelegramService dispatche le texte brut, même si message.text est ré-analysé.
    await service.dispatch(raw, 678n, event);

    const [, storedText, storedEntities] = (reminders.configureMessage as jest.Mock).mock.calls[0];
    expect(storedText).toBe(body);
    expect(storedText).not.toContain('**');
    expect(storedEntities).toEqual([
      {
        className: 'MessageEntityTextUrl',
        offset: 'des '.length,
        length: 'Consignes Nationales'.length,
        url: 'https://example.com/consignes',
      },
    ]);
  });

  it('plans the reminder with an ISO date', async () => {
    const { service, reminders } = createService();

    await service.dispatch('.rappel planifier 2026-11-01T10:00:00Z', 678n);
    expect(reminders.plan).toHaveBeenCalledWith(678n, new Date('2026-11-01T10:00:00Z'));
  });

  it('sets the option state with .rappel set', async () => {
    const { service, reminders } = createService();

    await service.dispatch('.rappel set en_cours', 678n);

    expect(reminders.setOptionStatus).toHaveBeenCalledWith(678n, 'en_cours');
  });

  it('explains the usage of .rappel set without a state', async () => {
    const { service, reminders } = createService();

    await expect(service.dispatch('.rappel set', 678n)).resolves.toContain(
      'Usage: .rappel set <état>',
    );
    expect(reminders.setOptionStatus).not.toHaveBeenCalled();
  });

  it('deletes the current reminder and all its data', async () => {
    const { service, reminders } = createService();

    await expect(service.dispatch('.rappel delete', 678n)).resolves.toBe(
      'Rappel supprimé définitivement.',
    );
    expect(reminders.delete).toHaveBeenCalledWith(678n);
  });

  it('returns the help text for .help', async () => {
    const { service, reminders } = createService();

    await expect(service.dispatch('.help', 123n)).resolves.toBe(HELP_TEXT);
    expect(reminders.selectFromReply).not.toHaveBeenCalled();
  });

  it('selects a whole poll from the reply context', async () => {
    const { service, campaigns } = createService();
    const event = { message: { replyTo: { replyToMsgId: 42 } } } as unknown as NewMessageEvent;

    await expect(service.dispatch('.sondage', 678n, event)).resolves.toBe(
      'Sondage sélectionné.',
    );
    expect(campaigns.selectFromReply).toHaveBeenCalledWith(678n, event);
  });

  it('configures the poll campaign message', async () => {
    const { service, campaigns } = createService();

    await expect(service.dispatch('.sondage msg Bonjour', 678n)).resolves.toBe(
      'Message de relance enregistré.',
    );
    expect(campaigns.configureMessage).toHaveBeenCalledWith(678n, 'Bonjour', undefined);
  });

  it('dispatches poll status and send actions', async () => {
    const { service, campaigns } = createService();

    await expect(service.dispatch('.sondage status', 678n)).resolves.toEqual({
      text: 'Statut.',
    });
    await expect(service.dispatch('.sondage send', 678n)).resolves.toBe(
      'Relance lancée.',
    );
    expect(campaigns.status).toHaveBeenCalledWith(678n);
    expect(campaigns.send).toHaveBeenCalledWith(678n);
  });
});
