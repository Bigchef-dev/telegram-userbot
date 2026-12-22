import { Api } from 'teleproto';

export interface StoredEntity extends Record<string, unknown> {
  className: string;
}

/**
 * Convertit les entités Telegram en JSON stockable en base.
 */
export function serializeEntities(
  entities: Api.TypeMessageEntity[] | undefined,
): StoredEntity[] | undefined {
  if (!entities || entities.length === 0) return undefined;

  return entities
    .map((entity) => {
      const record = entity as unknown as Record<string, unknown> & {
        className?: string;
        CONSTRUCTOR_ID?: number;
      };
      const className = record.className;
      if (!className) return null;

      const stored: StoredEntity = { className };
      for (const [key, value] of Object.entries(record)) {
        if (key === 'className' || key === 'CONSTRUCTOR_ID' || key === 'SUBCLASS_OF_ID') continue;
        if (key === 'classType' || key === 'originalArgs') continue;
        if (key.startsWith('_')) continue;
        if (typeof value === 'function' || value === undefined) continue;
        stored[key] = value;
      }
      return stored;
    })
    .filter((entity): entity is StoredEntity => entity !== null);
}

/**
 * Reconstruit des entités Telegram à partir du JSON stocké.
 */
export function deserializeEntities(raw: unknown): Api.TypeMessageEntity[] | undefined {
  if (!Array.isArray(raw) || raw.length === 0) return undefined;

  const entities: Api.TypeMessageEntity[] = [];
  for (const item of raw) {
    if (!item || typeof item !== 'object') continue;
    const { className, ...fields } = item as StoredEntity;
    if (typeof className !== 'string' || !className.startsWith('MessageEntity')) continue;

    const ctor = (Api as unknown as Record<string, unknown>)[className];
    if (typeof ctor !== 'function') continue;

    try {
      entities.push(
        new (ctor as new (args: Record<string, unknown>) => Api.TypeMessageEntity)(fields),
      );
    } catch {
      // Entité inconnue : ignorée pour ne pas bloquer l'envoi.
    }
  }
  return entities.length > 0 ? entities : undefined;
}

/**
 * Découpe les entités d'un message complet sur la sous-chaîne réellement stockée.
 */
export function sliceEntities(
  entities: Api.TypeMessageEntity[] | undefined,
  fullText: string,
  slice: string,
  startIndex?: number,
): Api.TypeMessageEntity[] | undefined {
  if (!entities || entities.length === 0 || !slice) return undefined;

  const start = startIndex ?? fullText.indexOf(slice);
  if (start < 0) return undefined;
  const end = start + slice.length;

  const sliced = entities
    .filter((entity) => entity.offset >= start && entity.offset + entity.length <= end)
    .map((entity) => {
      const cloned = Object.assign(
        Object.create(Object.getPrototypeOf(entity)) as Api.TypeMessageEntity,
        entity,
      );
      cloned.offset -= start;
      return cloned;
    });

  return sliced.length > 0 ? sliced : undefined;
}
