import type { DestinationStream } from 'pino';
import { PinoLoggerService } from '../src/logging/pino-logger.service';

function createLogger() {
  const lines: string[] = [];
  const stream = {
    write: (chunk: string) => {
      lines.push(chunk);
      return true;
    },
  } as unknown as DestinationStream;

  return { logger: new PinoLoggerService({ level: 'trace' }, stream), lines };
}

function lastRecord(lines: string[]): Record<string, any> {
  return JSON.parse(lines[lines.length - 1]);
}

describe('PinoLoggerService', () => {
  it('writes a structured JSON log with context', () => {
    const { logger, lines } = createLogger();

    logger.log('hello', 'TestContext');

    expect(lastRecord(lines)).toMatchObject({
      level: 'info',
      context: 'TestContext',
      service: 'telegram-user-message',
      msg: 'hello',
    });
    expect(lastRecord(lines).time).toBeDefined();
  });

  it('merges structured fields and serializes errors', () => {
    const { logger, lines } = createLogger();

    logger.error({ event: 'command.failed', command: 'rappel', err: new Error('boom') }, 'CommandService');

    const record = lastRecord(lines);
    expect(record).toMatchObject({
      level: 'error',
      context: 'CommandService',
      event: 'command.failed',
      msg: 'command.failed',
      command: 'rappel',
    });
    expect(record.err.message).toBe('boom');
    expect(record.err.stack).toContain('boom');
  });

  it('supports the Nest error(message, stack, context) signature', () => {
    const { logger, lines } = createLogger();

    logger.error('oops', 'Error: oops\n    at somewhere', 'TestContext');

    expect(lastRecord(lines)).toMatchObject({
      level: 'error',
      context: 'TestContext',
      msg: 'oops',
    });
    expect(lastRecord(lines).trace).toContain('Error: oops');
  });

  it('redacts sensitive fields', () => {
    const { logger, lines } = createLogger();

    logger.log({ event: 'auth', sessionString: 'secret', apiHash: 'secret' }, 'TestContext');

    expect(lastRecord(lines)).toMatchObject({
      sessionString: '[redacted]',
      apiHash: '[redacted]',
    });
  });
});
