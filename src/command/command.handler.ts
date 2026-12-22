import { CommandName, ParsedCommand } from './command.parser';
import type { CommandResult } from './command.reply';
import type { NewMessageEvent } from 'teleproto/events';

export interface CommandHandler {
  readonly command: CommandName;
  execute(command: ParsedCommand, userId: bigint, context?: NewMessageEvent): Promise<CommandResult>;
}
