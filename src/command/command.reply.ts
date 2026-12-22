import type { StoredEntity } from './entity.util';

export interface CommandFile {
  path: string;
  name: string;
}

export interface CommandReply {
  text: string;
  entities?: StoredEntity[];
  file?: CommandFile;
}

export type CommandResult = string | CommandReply;

/** Construit un message et les entités (liens) alignées sur ses offsets. */
export class TextBuilder {
  private buffer = '';
  private entities: StoredEntity[] = [];

  push(text: string): this {
    this.buffer += text;
    return this;
  }

  line(text = ''): this {
    return this.push(`${text}\n`);
  }

  link(text: string, url: string): this {
    this.entities.push({
      className: 'MessageEntityTextUrl',
      offset: this.buffer.length,
      length: text.length,
      url,
    });
    return this.push(text);
  }

  /** Pousse un texte cliquable seulement si une URL fiable est disponible. */
  pushLabel(text: string, url?: string | null): this {
    return url ? this.link(text, url) : this.push(text);
  }

  append(reply: CommandReply): this {
    const shift = this.buffer.length;
    this.buffer += reply.text;
    for (const entity of reply.entities ?? []) {
      this.entities.push({ ...entity, offset: Number(entity.offset) + shift });
    }
    return this;
  }

  build(): CommandReply {
    const text = this.buffer.replace(/\n+$/, '');
    return { text, entities: this.entities.length > 0 ? this.entities : undefined };
  }
}

export function toCommandReply(result: CommandResult): CommandReply {
  return typeof result === 'string' ? { text: result } : result;
}

export const TELEGRAM_TEXT_LIMIT = 4096;

/** Tronque une réponse trop longue et supprime les entités qui dépassent. */
export function truncateReply(reply: CommandReply, limit = TELEGRAM_TEXT_LIMIT - 96): CommandReply {
  if (reply.text.length <= limit) return reply;

  const text = `${reply.text.slice(0, limit - 1)}…`;
  const entities = (reply.entities ?? []).filter(
    (entity) => Number(entity.offset) + Number(entity.length) <= text.length,
  );
  return { ...reply, text, entities: entities.length > 0 ? entities : undefined };
}
