import { Module } from '@nestjs/common';
import { PollModule } from '../poll/poll.module';
import { PrismaModule } from '../prisma/prisma.module';
import { QueueModule } from '../queue/queue.module';
import { TelegramClientModule } from '../telegram/telegram-client.module';
import { ReminderService } from './reminder.service';

@Module({
  imports: [PrismaModule, TelegramClientModule, PollModule, QueueModule],
  providers: [ReminderService],
  exports: [ReminderService],
})
export class ReminderModule {}
