import { Global, Module } from '@nestjs/common';
import { ConfigService } from '@nestjs/config';
import { Test } from '@nestjs/testing';
import { CommandService } from '../src/command/command.service';
import { PollAudienceService } from '../src/poll/poll-audience.service';
import { PollCampaignService } from '../src/poll/poll-campaign.service';
import { PollModule } from '../src/poll/poll.module';
import { PollSyncService } from '../src/poll/poll-sync.service';
import { PrismaService } from '../src/prisma/prisma.service';
import { ReminderService } from '../src/reminder/reminder.service';
import { TelegramClientService } from '../src/telegram/telegram-client.service';
import { TelegramModule } from '../src/telegram/telegram.module';
import { TelegramService } from '../src/telegram/telegram.service';

@Global()
@Module({
  providers: [
    {
      provide: ConfigService,
      useValue: {
        get: jest.fn((_key: string, fallback: unknown) => fallback),
        getOrThrow: jest.fn(),
      },
    },
  ],
  exports: [ConfigService],
})
class TestDependenciesModule {}

describe('DI graph', () => {
  it('resolves command and telegram providers', async () => {
    const moduleRef = await Test.createTestingModule({
      imports: [TestDependenciesModule, TelegramModule, PollModule],
    })
      .overrideProvider(PrismaService)
      .useValue({})
      .compile();

    expect(moduleRef.get(CommandService)).toBeInstanceOf(CommandService);
    expect(moduleRef.get(ReminderService)).toBeInstanceOf(ReminderService);
    expect(moduleRef.get(TelegramService)).toBeInstanceOf(TelegramService);
    expect(moduleRef.get(TelegramClientService)).toBeInstanceOf(TelegramClientService);
    expect(moduleRef.get(PollSyncService)).toBeInstanceOf(PollSyncService);
    expect(moduleRef.get(PollAudienceService)).toBeInstanceOf(PollAudienceService);
    expect(moduleRef.get(PollCampaignService)).toBeInstanceOf(PollCampaignService);

    await moduleRef.close();
  });
});
