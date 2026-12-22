import { Injectable } from '@nestjs/common';
import type { NewMessageEvent } from 'teleproto/events';
import { ReminderService } from '../../reminder/reminder.service';
import { serializeEntities, sliceEntities } from '../entity.util';
import { CommandHandler } from '../command.handler';
import { CommandName, ParsedCommand } from '../command.parser';
import type { CommandResult } from '../command.reply';

@Injectable()
export class ReminderCommandHandler implements CommandHandler {
  readonly command: CommandName = 'rappel';

  constructor(private readonly reminders: ReminderService) {}

  async execute(
    command: ParsedCommand,
    userId: bigint,
    context?: NewMessageEvent,
  ): Promise<CommandResult> {
    const [action, ...args] = command.args;

    if (!action) {
      return context?.message?.replyTo?.pollOption
        ? this.reminders.selectFromReply(userId, context)
        : this.reminders.list(userId);
    }
    if (action === 'list') return this.reminders.list(userId);
    if (action === 'users') return this.reminders.users();
    if (action === 'status') return this.reminders.status(userId);
    if (action === 'forget') return this.reminders.forget(userId);
    if (action === 'delete') return this.reminders.delete(userId);
    if (action === 'set') {
      const state = command.rawArgs.replace(/^set(?:\s+|$)/, '').trim();
      if (!state) {
        return [
          'Usage: .rappel set <état>',
          'États : EN_ATTENTE, SCHEDULED, EN_COURS, FERME',
        ].join('\n');
      }
      return this.reminders.setOptionStatus(userId, state);
    }
    if (action === 'select' && /^\d+$/.test(args[0] ?? '')) {
      return this.reminders.selectByIndex(userId, Number(args[0]));
    }
    if (action === 'msg') {
      const text = command.rawArgs.replace(/^msg(?:\s+|$)/, '');
      if (text.trim().length > 0) {
        const fullText = context?.message?.rawText ?? context?.message?.text ?? '';
        // Le corps est la fin du message : évite un indexOf ambigu.
        const startIndex = fullText.trimEnd().length - text.length;
        const entities = sliceEntities(
          context?.message?.entities,
          fullText,
          text,
          startIndex,
        );
        await this.reminders.configureMessage(userId, text, serializeEntities(entities));
        return 'Message du rappel enregistré.';
      }
    }
    if (action === 'send' && args.length === 0) return this.reminders.send(userId);
    if (action === 'planifier' && args.length === 1) {
      const date = new Date(args[0]);
      if (!Number.isNaN(date.getTime())) return this.reminders.plan(userId, date);
    }

    return [
      'Usage:',
      '.rappel [en réponse à une option]',
      '.rappel list | .rappel users | .rappel select <n> | .rappel status | .rappel forget | .rappel delete',
      '.rappel msg <message> | .rappel send | .rappel planifier <date ISO>',
      '.rappel set <EN_ATTENTE|SCHEDULED|EN_COURS|FERME>',
    ].join('\n');
  }
}
