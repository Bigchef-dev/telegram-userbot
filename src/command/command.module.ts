import { Module } from '@nestjs/common';
import { PollModule } from '../poll/poll.module';
import { ReminderModule } from '../reminder/reminder.module';
import { CommandParser } from './command.parser';
import { CommandService } from './command.service';
import { GroupCommandHandler } from './handlers/group.command-handler';
import { HelpCommandHandler } from './handlers/help.command-handler';
import { PollCommandHandler } from './handlers/poll.command-handler';
import { ReminderCommandHandler } from './handlers/reminder.command-handler';
import { UncibleCommandHandler } from './handlers/uncible.command-handler';

@Module({
  imports: [ReminderModule, PollModule],
  providers: [
    CommandParser,
    CommandService,
    ReminderCommandHandler,
    PollCommandHandler,
    UncibleCommandHandler,
    GroupCommandHandler,
    HelpCommandHandler,
  ],
  exports: [CommandParser, CommandService],
})
export class CommandModule {}
