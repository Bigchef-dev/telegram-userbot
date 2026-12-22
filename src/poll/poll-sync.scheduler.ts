import { Injectable, Logger, OnModuleDestroy, OnModuleInit } from '@nestjs/common';
import { ConfigService } from '@nestjs/config';
import { PollSyncService } from './poll-sync.service';

@Injectable()
export class PollSyncScheduler implements OnModuleInit, OnModuleDestroy {
  private readonly logger = new Logger(PollSyncScheduler.name);
  private timer?: NodeJS.Timeout;
  private running = false;

  constructor(
    private readonly pollSync: PollSyncService,
    private readonly config: ConfigService,
  ) {}

  onModuleInit(): void {
    const interval = this.config.get<number>('POLL_SYNC_INTERVAL_MS', 60_000);
    this.timer = setInterval(() => void this.tick(), interval);
    this.timer.unref();
  }

  onModuleDestroy(): void {
    if (this.timer) clearInterval(this.timer);
  }

  async tick(): Promise<void> {
    if (this.running) return;
    this.running = true;
    try {
      await this.pollSync.syncAll();
    } catch (error) {
      this.logger.error(
        { event: 'poll.sync_failed', err: error },
        PollSyncScheduler.name,
      );
    } finally {
      this.running = false;
    }
  }
}
