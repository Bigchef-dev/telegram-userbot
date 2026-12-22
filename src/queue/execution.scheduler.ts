import { Injectable, Logger, OnModuleDestroy, OnModuleInit } from '@nestjs/common';
import { ConfigService } from '@nestjs/config';
import { ExecutionService } from './execution.service';

@Injectable()
export class ExecutionScheduler implements OnModuleInit, OnModuleDestroy {
  private readonly logger = new Logger(ExecutionScheduler.name);
  private timer?: NodeJS.Timeout;
  private running = false;
  private readonly sendDelayMs: number;

  constructor(
    private readonly execution: ExecutionService,
    private readonly config: ConfigService,
  ) {
    this.sendDelayMs = this.config.get<number>('CAMPAIGN_SEND_DELAY_MS', 2000);
  }

  onModuleInit(): void {
    const interval = this.config.get<number>('EXECUTION_POLL_INTERVAL_MS', 10000);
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
      const taskIds = await this.execution.findDueTaskIds();
      for (let index = 0; index < taskIds.length; index += 1) {
        const taskId = taskIds[index];
        try {
          await this.execution.execute(taskId);
        } catch (error) {
          this.logger.error(
            { event: 'execution.task_failed', taskId, err: error },
            ExecutionScheduler.name,
          );
        }
        if (index < taskIds.length - 1 && this.sendDelayMs > 0) {
          await new Promise((resolve) => setTimeout(resolve, this.sendDelayMs));
        }
      }
      await this.execution.reconcileScheduledDeliveries();
    } catch (error) {
      this.logger.error(
        { event: 'execution.scan_failed', err: error },
        ExecutionScheduler.name,
      );
    } finally {
      this.running = false;
    }
  }
}
