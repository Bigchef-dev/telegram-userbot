import { Module } from '@nestjs/common';
import { PrismaModule } from '../prisma/prisma.module';
import { TelegramClientModule } from '../telegram/telegram-client.module';
import { ExecutionScheduler } from './execution.scheduler';
import { ExecutionService } from './execution.service';

@Module({
  imports: [PrismaModule, TelegramClientModule],
  providers: [ExecutionService, ExecutionScheduler],
  exports: [ExecutionService, ExecutionScheduler],
})
export class QueueModule {}
