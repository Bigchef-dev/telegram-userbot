import {
  TELEGRAM_TEXT_LIMIT,
  TextBuilder,
  toCommandReply,
  truncateReply,
} from '../src/command/command.reply';

describe('TextBuilder', () => {
  it('tracks link offsets across lines', () => {
    const reply = new TextBuilder()
      .line('Envois (2) :')
      .link('Alice', 'https://t.me/alice')
      .line(' — DONE')
      .link('Bob', 'tg://user?id=43')
      .line(' — EN_ATTENTE')
      .build();

    expect(reply.text).toBe('Envois (2) :\nAlice — DONE\nBob — EN_ATTENTE');
    expect(reply.entities).toEqual([
      {
        className: 'MessageEntityTextUrl',
        offset: reply.text.indexOf('Alice'),
        length: 'Alice'.length,
        url: 'https://t.me/alice',
      },
      {
        className: 'MessageEntityTextUrl',
        offset: reply.text.indexOf('Bob'),
        length: 'Bob'.length,
        url: 'tg://user?id=43',
      },
    ]);
  });

  it('appends a reply and shifts its entities', () => {
    const inner = new TextBuilder().link('Alice', 'https://t.me/alice').build();
    const reply = new TextBuilder().line('Header').append(inner).build();

    expect(reply.text).toBe('Header\nAlice');
    expect(reply.entities?.[0]).toEqual(
      expect.objectContaining({ offset: reply.text.indexOf('Alice'), length: 5 }),
    );
  });

  it('returns no entities for plain text', () => {
    expect(new TextBuilder().line('Rien à signaler').build()).toEqual({
      text: 'Rien à signaler',
      entities: undefined,
    });
  });
});

describe('truncateReply', () => {
  it('keeps short replies untouched', () => {
    const reply = { text: 'court' };
    expect(truncateReply(reply)).toBe(reply);
  });

  it('truncates long text and drops entities past the cut', () => {
    const builder = new TextBuilder().link('Début', 'https://t.me/a');
    builder.push('x'.repeat(TELEGRAM_TEXT_LIMIT));
    builder.link('Fin', 'https://t.me/b');

    const reply = truncateReply(builder.build());

    expect(reply.text.length).toBeLessThanOrEqual(TELEGRAM_TEXT_LIMIT - 96);
    expect(reply.text.endsWith('…')).toBe(true);
    expect(reply.entities).toEqual([
      expect.objectContaining({ url: 'https://t.me/a' }),
    ]);
  });
});

describe('toCommandReply', () => {
  it('normalizes a string result', () => {
    expect(toCommandReply('ok')).toEqual({ text: 'ok' });
  });

  it('keeps a structured result', () => {
    const reply = { text: 'ok', entities: [] };
    expect(toCommandReply(reply)).toBe(reply);
  });
});
