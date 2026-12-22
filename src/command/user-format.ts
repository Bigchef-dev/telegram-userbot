import type { PrismaService } from '../prisma/prisma.service';
import type { TelegramClientService } from '../telegram/telegram-client.service';

export interface UserLike {
  username?: string | null;
  displayName?: string | null;
  idTelegram?: bigint;
}

export interface ResolvedProfile {
  name: string;
  username: string | null;
  userId: bigint;
}

/** Libellé : @username public en priorité, sinon Prénom Nom, sinon #id. */
export function userLabel(user: UserLike | null, userId: bigint): string {
  if (user?.username) return `@${user.username}`;
  return user?.displayName || `#${userId}`;
}

/** Lien de profil : t.me si @username, sinon lien interne par identifiant. */
export function userLink(user: UserLike | null, userId?: bigint): string {
  if (user?.username) return `https://t.me/${user.username}`;
  return `tg://user?id=${user?.idTelegram ?? userId ?? 0}`;
}

/** Complète les profils manquants et met à jour le cache en base (best-effort). */
export async function resolveProfiles(
  telegram: TelegramClientService,
  prisma: PrismaService,
  subscriptions: {
    userId: bigint;
    user?: { username: string | null; displayName: string | null } | null;
  }[],
): Promise<ResolvedProfile[]> {
  return Promise.all(
    subscriptions.map(async (subscription) => {
      let displayName = subscription.user?.displayName ?? null;
      let username = subscription.user?.username ?? null;

      if (!displayName || !username) {
        let profile: { displayName: string | null; username: string | null } | null = null;
        try {
          profile = await telegram.getProfile(subscription.userId);
        } catch {
          profile = null;
        }
        displayName = profile?.displayName ?? displayName;
        username = profile?.username ?? username;

        if (profile) {
          try {
            await prisma.user.update({
              where: { idTelegram: subscription.userId },
              data: {
                ...(displayName ? { displayName } : {}),
                ...(username ? { username } : {}),
              },
            });
          } catch {
            // Cache de profil best-effort : l'affichage ne doit pas échouer.
          }
        }
      }

      return {
        name: userLabel({ username, displayName }, subscription.userId),
        username,
        userId: subscription.userId,
      };
    }),
  );
}
