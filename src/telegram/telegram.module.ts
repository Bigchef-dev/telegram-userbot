import { Module } from '@nestjs/common';
import { CommandModule } from '../command/command.module';
import { TelegramClientModule } from './telegram-client.module';
import { TelegramService } from './telegram.service';

@Module({
  imports: [CommandModule, TelegramClientModule],
  providers: [TelegramService],
  exports: [TelegramService, TelegramClientModule],
})
export class TelegramModule {}
