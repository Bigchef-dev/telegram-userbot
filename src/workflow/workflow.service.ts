import { Injectable, Logger } from '@nestjs/common';
import { PrismaService } from '../prisma/prisma.service';

@Injectable()
export class WorkflowService {
  private readonly logger = new Logger(WorkflowService.name);

  constructor(private readonly prisma: PrismaService) {}

  async deactivateTrigger(extRef: string): Promise<void> {
    const { count } = await this.prisma.trigger.updateMany({
      where: { extRef, triggerType: 'POLL_OPTION' },
      data: { isActive: false },
    });
    this.logger.log(
      { event: 'workflow.trigger_deactivated', extRef, count },
      WorkflowService.name,
    );
  }
}
