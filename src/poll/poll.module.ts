import { Module } from '@nestjs/common';
import { PrismaModule } from '../prisma/prisma.module';
import { TelegramClientModule } from '../telegram/telegram-client.module';
import { PollAudienceService } from './poll-audience.service';
import { PollCampaignService } from './poll-campaign.service';
import { PollSyncScheduler } from './poll-sync.scheduler';
import { PollSyncService } from './poll-sync.service';

@Module({
  imports: [PrismaModule, TelegramClientModule],
  providers: [
    PollAudienceService,
    PollCampaignService,
    PollSyncService,
    PollSyncScheduler,
  ],
  exports: [PollAudienceService, PollCampaignService, PollSyncService],
})
export class PollModule {}
