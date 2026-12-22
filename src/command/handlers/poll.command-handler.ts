import { Injectable, NotFoundException } from '@nestjs/common';
import type { NewMessageEvent } from 'teleproto/events';
import { PollCampaignService } from '../../poll/poll-campaign.service';
import { TelegramAudienceError } from '../../telegram/telegram-client.service';
import { serializeEntities, sliceEntities } from '../entity.util';
import { CommandHandler } from '../command.handler';
import { CommandName, ParsedCommand } from '../command.parser';
import type { CommandResult } from '../command.reply';

const USAGE = [
  'Usage:',
  '.sondage (en réponse au message du sondage)',
  '.sondage list | .sondage select <n>',
  '.sondage msg <message> | .sondage send',
  '.sondage status | .sondage users [page] | .sondage history',
  '.sondage retry | .sondage export | .sondage stop | .sondage delete',
].join('\n');

@Injectable()
export class PollCommandHandler implements CommandHandler {
  readonly command: CommandName = 'sondage';

  constructor(private readonly campaigns: PollCampaignService) {}

  async execute(
    command: ParsedCommand,
    userId: bigint,
    context?: NewMessageEvent,
  ): Promise<CommandResult> {
    const [action, ...args] = command.args;

    try {
      if (!action) {
        return context?.message?.replyTo
          ? this.campaigns.selectFromReply(userId, context)
          : this.campaigns.list(userId);
      }
      if (action === 'list') return this.campaigns.list(userId);
      if (action === 'select' && /^\d+$/.test(args[0] ?? '')) {
        return this.campaigns.selectByIndex(userId, Number(args[0]));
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
          await this.campaigns.configureMessage(
            userId,
            text,
            serializeEntities(entities),
          );
          return 'Message de relance enregistré.';
        }
      }
      if (action === 'send') return this.campaigns.send(userId);
      if (action === 'status') return this.campaigns.status(userId);
      if (action === 'users') {
        const page = /^\d+$/.test(args[0] ?? '') ? Number(args[0]) : 1;
        return this.campaigns.users(userId, page);
      }
      if (action === 'history') return this.campaigns.history(userId);
      if (action === 'retry') return this.campaigns.retry(userId);
      if (action === 'export') return this.campaigns.export(userId);
      if (action === 'stop') return this.campaigns.stop(userId);
      if (action === 'delete') return this.campaigns.delete(userId);
    } catch (error) {
      if (
        error instanceof NotFoundException ||
        error instanceof TelegramAudienceError
      ) {
        return error.message;
      }
      throw error;
    }

    return USAGE;
  }
}
