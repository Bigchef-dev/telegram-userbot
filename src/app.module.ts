import { Module } from '@nestjs/common';
import { ConfigModule } from '@nestjs/config';
import * as Joi from 'joi';
import { CommandModule } from './command/command.module';
import { PollModule } from './poll/poll.module';
import { PrismaModule } from './prisma/prisma.module';
import { QueueModule } from './queue/queue.module';
import { TelegramModule } from './telegram/telegram.module';
import { WorkflowModule } from './workflow/workflow.module';

@Module({
  imports: [
    ConfigModule.forRoot({
      isGlobal: true,
      validationSchema: Joi.object({
        API_ID: Joi.number().integer().positive().required(),
        API_HASH: Joi.string().min(10).required(),
        SESSION_STRING: Joi.string().allow('').required(),
        DATABASE_URL: Joi.string().pattern(/^file:.+/).required(),
        PORT: Joi.number().port().default(3000),
        EXECUTION_POLL_INTERVAL_MS: Joi.number().integer().min(1000).default(10000),
        POLL_SYNC_INTERVAL_MS: Joi.number().integer().min(10000).default(60000),
        CAMPAIGN_SEND_DELAY_MS: Joi.number().integer().min(0).default(2000),
        LOG_LEVEL: Joi.string()
          .valid('fatal', 'error', 'warn', 'info', 'debug', 'trace')
          .default('info'),
        LOG_PRETTY: Joi.string().valid('true', 'false').default('false'),
        TELEGRAM_AUTOCONNECT: Joi.string().valid('true', 'false').default('true'),
      }),
    }),
    PrismaModule,
    TelegramModule,
    WorkflowModule,
    CommandModule,
    QueueModule,
    PollModule,
  ],
})
export class AppModule {}
