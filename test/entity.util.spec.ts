import { Api } from 'teleproto';
import {
  deserializeEntities,
  serializeEntities,
  sliceEntities,
} from '../src/command/entity.util';

const FULL = '.rappel msg Salut\nclique ici https://ex.com fin';
const TEXT = 'Salut\nclique ici https://ex.com fin';

function linkEntity(): Api.TypeMessageEntity {
  const offset = FULL.indexOf('https://ex.com');
  return new Api.MessageEntityTextUrl({
    offset,
    length: 'https://ex.com'.length,
    url: 'https://example.com/page',
  });
}

describe('entity.util', () => {
  it('slices entities to the stored message and shifts offsets', () => {
    const sliced = sliceEntities([linkEntity()], FULL, TEXT);

    expect(sliced).toHaveLength(1);
    expect(sliced?.[0].offset).toBe(TEXT.indexOf('https://ex.com'));
    expect(sliced?.[0].length).toBe('https://ex.com'.length);
  });

  it('serializes and restores a text link entity', () => {
    const stored = serializeEntities(sliceEntities([linkEntity()], FULL, TEXT));

    expect(stored).toEqual([
      {
        className: 'MessageEntityTextUrl',
        offset: TEXT.indexOf('https://ex.com'),
        length: 'https://ex.com'.length,
        url: 'https://example.com/page',
      },
    ]);

    const restored = deserializeEntities(stored);
    expect(restored).toHaveLength(1);
    expect(restored?.[0]).toBeInstanceOf(Api.MessageEntityTextUrl);
    expect((restored?.[0] as Api.MessageEntityTextUrl).url).toBe(
      'https://example.com/page',
    );
  });

  it('keeps bold segments around a link', () => {
    const offset = FULL.indexOf('clique ici');
    const entities = [
      new Api.MessageEntityBold({ offset, length: 'clique ici'.length }),
      linkEntity(),
    ];

    const restored = deserializeEntities(serializeEntities(sliceEntities(entities, FULL, TEXT)));

    expect(restored?.map((entity) => entity.className)).toEqual([
      'MessageEntityBold',
      'MessageEntityTextUrl',
    ]);
  });

  it('ignores unknown entity classes', () => {
    expect(deserializeEntities([{ className: 'NotAnEntity', offset: 0, length: 1 }])).toBeUndefined();
    expect(deserializeEntities([{ className: 'process', offset: 0, length: 1 }])).toBeUndefined();
  });

  it('returns undefined when there is no entity', () => {
    expect(serializeEntities(undefined)).toBeUndefined();
    expect(serializeEntities([])).toBeUndefined();
    expect(deserializeEntities(undefined)).toBeUndefined();
    expect(deserializeEntities([])).toBeUndefined();
    expect(sliceEntities(undefined, FULL, TEXT)).toBeUndefined();
  });
});
