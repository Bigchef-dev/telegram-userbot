import { Injectable } from '@nestjs/common';
import { CommandHandler } from '../command.handler';
import { CommandName } from '../command.parser';

@Injectable()
export class GroupCommandHandler implements CommandHandler {
  readonly command: CommandName = 'group';

  async execute(): Promise<string> {
    return 'Template .group prêt à être implémenté.';
  }
}
