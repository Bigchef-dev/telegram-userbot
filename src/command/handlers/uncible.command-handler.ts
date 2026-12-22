import { Injectable } from '@nestjs/common';
import type { NewMessageEvent } from 'teleproto/events';
import { ReminderService } from '../../reminder/reminder.service';
import { CommandHandler } from '../command.handler';
import { CommandName, ParsedCommand } from '../command.parser';

@Injectable()
export class UncibleCommandHandler implements CommandHandler {
  readonly command: CommandName = 'uncible';

  constructor(private readonly reminders: ReminderService) {}

  async execute(_command: ParsedCommand, userId: bigint, context?: NewMessageEvent): Promise<string> {
    if (!context?.message?.replyTo?.pollOption) {
      return 'Usage: répondez au message de l’option avec .uncible';
    }
    return this.reminders.removeFromReply(userId, context);
  }
}
