import { Injectable, LoggerService } from '@nestjs/common';
import pino, {
  type DestinationStream,
  type Logger as PinoLogger,
  type LoggerOptions,
} from 'pino';

type PinoLevel = 'fatal' | 'error' | 'warn' | 'info' | 'debug' | 'trace';

@Injectable()
export class PinoLoggerService implements LoggerService {
  private readonly logger: PinoLogger;

  constructor(options: LoggerOptions = {}, destination?: DestinationStream) {
    const baseOptions: LoggerOptions = {
      level: process.env.LOG_LEVEL ?? 'info',
      base: { service: process.env.SERVICE_NAME ?? 'telegram-user-message' },
      timestamp: pino.stdTimeFunctions.isoTime,
      formatters: { level: (label) => ({ level: label }) },
      redact: {
        paths: ['session', 'sessionString', 'apiHash', '*.session', '*.sessionString', '*.apiHash'],
        censor: '[redacted]',
      },
      ...options,
    };

    if (!destination && process.env.LOG_PRETTY === 'true') {
      try {
        require.resolve('pino-pretty');
        baseOptions.transport = {
          target: 'pino-pretty',
          options: {
            colorize: true,
            translateTime: 'SYS:standard',
            ignore: 'pid,hostname,service',
          },
        };
      } catch {
        // pino-pretty absent (production) : on garde les logs JSON.
      }
    }

    this.logger = pino(baseOptions, destination);
  }

  log(message: unknown, ...optionalParams: unknown[]): void {
    this.write('info', message, optionalParams);
  }

  error(message: unknown, ...optionalParams: unknown[]): void {
    this.write('error', message, optionalParams);
  }

  warn(message: unknown, ...optionalParams: unknown[]): void {
    this.write('warn', message, optionalParams);
  }

  debug(message: unknown, ...optionalParams: unknown[]): void {
    this.write('debug', message, optionalParams);
  }

  verbose(message: unknown, ...optionalParams: unknown[]): void {
    this.write('trace', message, optionalParams);
  }

  fatal(message: unknown, ...optionalParams: unknown[]): void {
    this.write('fatal', message, optionalParams);
  }

  private write(level: PinoLevel, message: unknown, params: unknown[]): void {
    const context = this.extractContext(params);
    const error = params.find((value) => value instanceof Error);
    const trace = params.find(
      (value) => typeof value === 'string' && value.includes('\n'),
    );

    const fields: Record<string, unknown> = { context };
    if (error) fields.err = error;
    if (trace) fields.trace = trace;

    let payload = fields;
    let text = String(message ?? '');

    if (message !== null && typeof message === 'object') {
      const record = message as Record<string, unknown>;
      payload = { ...fields, ...record };
      const candidate = record.msg ?? record.event;
      text = typeof candidate === 'string' ? candidate : context;
    }

    try {
      (this.logger[level] as (obj: Record<string, unknown>, msg?: string) => void)(payload, text);
    } catch {
      // Le logging ne doit jamais interrompre le traitement.
    }
  }

  private extractContext(params: unknown[]): string {
    const last = params[params.length - 1];
    if (typeof last === 'string') {
      params.pop();
      return last;
    }
    return 'App';
  }
}
