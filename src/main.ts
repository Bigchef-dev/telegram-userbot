import 'dotenv/config';
import { ValidationPipe } from '@nestjs/common';
import { NestFactory } from '@nestjs/core';
import { AppModule } from './app.module';
import { PinoLoggerService } from './logging/pino-logger.service';

async function bootstrap(): Promise<void> {
  const logger = new PinoLoggerService();
  const app = await NestFactory.create(AppModule, { bufferLogs: true });

  app.useLogger(logger);
  app.flushLogs();
  app.useGlobalPipes(new ValidationPipe({ whitelist: true, transform: true }));
  app.enableShutdownHooks();

  const port = Number(process.env.PORT ?? 3000);
  await app.listen(port);
  logger.log({ event: 'app.started', port }, 'Bootstrap');
}

void bootstrap().catch((error: unknown) => {
  const logger = new PinoLoggerService();
  logger.error({ event: 'app.start_failed', err: error }, 'Bootstrap');
  process.exitCode = 1;
});
