import { Injectable, Logger } from '@nestjs/common';
import { CommandHandler } from './command.handler';
import { CommandParser, CommandName } from './command.parser';
import type { CommandResult } from './command.reply';
import { GroupCommandHandler } from './handlers/group.command-handler';
import { HelpCommandHandler } from './handlers/help.command-handler';
import { PollCommandHandler } from './handlers/poll.command-handler';
import { ReminderCommandHandler } from './handlers/reminder.command-handler';
import { UncibleCommandHandler } from './handlers/uncible.command-handler';
import type { NewMessageEvent } from 'teleproto/events';

export { HELP_TEXT } from './handlers/help.command-handler';

@Injectable()
export class CommandService {
  private readonly logger = new Logger(CommandService.name);
  private readonly handlers: ReadonlyMap<CommandName, CommandHandler>;

  constructor(
    private readonly parser: CommandParser,
    reminderHandler: ReminderCommandHandler,
    pollHandler: PollCommandHandler,
    uncibleHandler: UncibleCommandHandler,
    groupHandler: GroupCommandHandler,
    helpHandler: HelpCommandHandler,
  ) {
    this.handlers = new Map<CommandName, CommandHandler>([
      [reminderHandler.command, reminderHandler],
      [pollHandler.command, pollHandler],
      [uncibleHandler.command, uncibleHandler],
      [groupHandler.command, groupHandler],
      [helpHandler.command, helpHandler],
    ]);
  }

  async dispatch(
    text: string,
    userId: bigint,
    context?: NewMessageEvent,
  ): Promise<CommandResult> {
    const startedAt = Date.now();
    const command = this.parser.parse(text);
    if (!command) {
      this.logger.warn({ event: 'command.unknown', userId: userId.toString(), text }, CommandService.name);
      return 'Commande inconnue. Utilisez .help';
    }

    const handler = this.handlers.get(command.name);
    if (!handler) {
      this.logger.warn(
        { event: 'command.unhandled', command: command.name, userId: userId.toString() },
        CommandService.name,
      );
      return 'Commande inconnue. Utilisez .help';
    }

    try {
      const result = await handler.execute(command, userId, context);
      this.logger.log(
        {
          event: 'command.completed',
          command: command.name,
          userId: userId.toString(),
          durationMs: Date.now() - startedAt,
        },
        CommandService.name,
      );
      return result;
    } catch (error) {
      this.logger.error(
        {
          event: 'command.failed',
          command: command.name,
          userId: userId.toString(),
          durationMs: Date.now() - startedAt,
          err: error,
        },
        CommandService.name,
      );
      return 'Une erreur est survenue lors du traitement de la commande.';
    }
  }
}
