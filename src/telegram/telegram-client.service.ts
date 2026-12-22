import { Injectable, Logger, OnModuleDestroy, OnModuleInit } from '@nestjs/common';
import { ConfigService } from '@nestjs/config';
import { Api, TelegramClient } from 'teleproto';
import { StringSession } from 'teleproto/sessions';
import { FloodWaitError } from 'teleproto/errors';

export interface SendMessageOptions {
  replyTo?: number;
  schedule?: Date;
  entities?: Api.TypeMessageEntity[];
  linkPreview?: boolean;
}

export interface PollVoter {
  displayName: string | null;
  username: string | null;
}

export interface PollAudienceMember extends PollVoter {
  userId: bigint;
}

export interface ChatAudienceResult {
  members: Map<string, PollAudienceMember>;
  /** false si Telegram n'a renvoyé qu'une partie des membres. */
  complete: boolean;
  total: number | null;
}

export interface TelegramProfile {
  displayName: string | null;
  username: string | null;
}

export class TelegramAudienceError extends Error {
  constructor(
    readonly code:
      | 'unsupported_chat'
      | 'admin_required'
      | 'channel_private'
      | 'flood_wait'
      | 'unavailable',
    message: string,
  ) {
    super(message);
    this.name = 'TelegramAudienceError';
  }
}

@Injectable()
export class TelegramClientService implements OnModuleInit, OnModuleDestroy {
  private readonly logger = new Logger(TelegramClientService.name);
  private client?: TelegramClient;
  private selfId?: string | null;

  constructor(private readonly config: ConfigService) {}

  async onModuleInit(): Promise<void> {
    if (this.config.get<string>('TELEGRAM_AUTOCONNECT', 'true') === 'false') return;

    const apiId = this.config.getOrThrow<number>('API_ID');
    const apiHash = this.config.getOrThrow<string>('API_HASH');
    const session = this.config.get<string>('SESSION_STRING', '');
    this.client = new TelegramClient(new StringSession(session), apiId, apiHash, {
      connectionRetries: 5,
    });
    await this.client.connect();
    this.logger.log({ event: 'telegram.connected' }, TelegramClientService.name);
  }

  async onModuleDestroy(): Promise<void> {
    if (this.client) await this.client.disconnect();
  }

  getClient(): TelegramClient {
    if (!this.client) throw new Error('Le client Telegram n’est pas connecté');
    return this.client;
  }

  get connected(): boolean {
    return this.client !== undefined;
  }

  async sendMessage(chatId: string | number, text: string, options: SendMessageOptions = {}): Promise<Api.Message> {
    return this.getClient().sendMessage(chatId, {
      message: text,
      replyTo: options.replyTo,
      formattingEntities: options.entities,
      linkPreview: options.linkPreview ?? true,
      schedule: options.schedule ? Math.floor(options.schedule.getTime() / 1000) : undefined,
    });
  }

  async sendFile(
    chatId: string | number,
    file: string,
    caption?: string,
    replyTo?: number,
  ): Promise<Api.Message> {
    return this.getClient().sendFile(chatId, {
      file,
      caption,
      replyTo,
      forceDocument: true,
    });
  }

  async deleteScheduledMessage(chatId: string | number, messageId: number): Promise<void> {
    await this.getClient().deleteScheduledMessages(chatId, messageId);
  }

  async getScheduledMessage(chatId: string | number, messageId: number): Promise<Api.Message | null> {
    const messages = await this.getClient().getScheduledMessages(chatId, messageId);
    return messages.find((message) => message.id === messageId) ?? null;
  }

  async getDisplayName(userId: bigint | number | string): Promise<string | null> {
    const profile = await this.getProfile(userId);
    return profile?.displayName ?? null;
  }

  /** Nom affichable + username public (seule source fiable pour un lien t.me). */
  async getProfile(userId: bigint | number | string): Promise<TelegramProfile | null> {
    try {
      const client = this.getClient();
      const selfId = await this.getSelfId();
      const user =
        selfId === userId.toString()
          ? await client.getMe()
          : await client
              .getEntity(Number(userId))
              .then((entity) => (entity instanceof Api.User ? entity : null));

      if (!user) return null;
      return { displayName: this.userName(user), username: user.username ?? null };
    } catch (error) {
      this.logger.warn(
        { event: 'telegram.profile_failed', userId: userId.toString(), err: error },
        TelegramClientService.name,
      );
      return null;
    }
  }

  async getSelfId(): Promise<string | null> {
    if (this.selfId) return this.selfId;
    try {
      const me = await this.getClient().getMe();
      this.selfId = me.id.toString();
      return this.selfId;
    } catch (error) {
      this.logger.debug(
        { event: 'telegram.self_unavailable', err: error },
        TelegramClientService.name,
      );
      return null;
    }
  }

  private userName(user: Api.User): string | null {
    const name = [user.firstName, user.lastName].filter(Boolean).join(' ').trim();
    return name || user.username || null;
  }

  async getPollMessage(
    chatId: string | number,
    messageId: number,
  ): Promise<Api.Message | null> {
    const [message] = await this.getClient().getMessages(chatId, { ids: messageId });
    return message ?? null;
  }

  /** Lien direct vers le message d'un sondage (supergroupe/canal uniquement). */
  async buildMessageLink(
    chatId: string | number,
    messageId: number,
  ): Promise<string | null> {
    try {
      const entity = await this.getClient().getEntity(chatId);
      if (!(entity instanceof Api.Channel)) return null;
      if (entity.username) return `https://t.me/${entity.username}/${messageId}`;
      return `https://t.me/c/${entity.id.toString()}/${messageId}`;
    } catch (error) {
      this.logger.warn(
        { event: 'telegram.message_link_failed', chatId: String(chatId), err: error },
        TelegramClientService.name,
      );
      return null;
    }
  }

  /**
   * Membres d'un supergroupe/canal, hors compte opérateur et bots.
   * Les groupes basiques et les conversations privées sont refusés.
   */
  async getChatAudience(
    chatId: string | number,
  ): Promise<ChatAudienceResult> {
    try {
      const client = this.getClient();
      const entity = await client.getEntity(chatId);
      if (!(entity instanceof Api.Channel)) {
        throw new TelegramAudienceError(
          'unsupported_chat',
          'Le sondage doit être publié dans un supergroupe ou un canal.',
        );
      }
      if (entity.left) {
        throw new TelegramAudienceError(
          'channel_private',
          'Le compte opérateur ne fait plus partie de ce groupe/canal.',
        );
      }

      const participants = await client.getParticipants(chatId, {
        filter: new Api.ChannelParticipantsRecent(),
        showTotal: true,
      });
      const total = participants.total ?? null;
      const complete = total === null || participants.length >= total;
      const selfId = await this.getSelfId();
      const members = new Map<string, PollAudienceMember>();

      for (const user of participants) {
        if (!(user instanceof Api.User)) continue;
        if (user.bot || user.deleted) continue;
        const rawId = user.id.toString();
        if (selfId === rawId) continue;
        members.set(rawId, {
          userId: BigInt(rawId),
          displayName: this.userName(user),
          username: user.username ?? null,
        });
      }
      if (!complete) {
        this.logger.warn(
          {
            event: 'telegram.audience_incomplete',
            chatId: String(chatId),
            received: participants.length,
            total,
          },
          TelegramClientService.name,
        );
      }
      return { members, complete, total };
    } catch (error) {
      if (error instanceof TelegramAudienceError) throw error;
      throw this.mapAudienceError(error);
    }
  }

  private mapAudienceError(error: unknown): TelegramAudienceError {
    const message = error instanceof Error ? error.message : String(error);
    if (error instanceof FloodWaitError) {
      return new TelegramAudienceError(
        'flood_wait',
        `Telegram limite les requêtes : réessayez dans ${error.seconds} s.`,
      );
    }
    if (message.includes('CHAT_ADMIN_REQUIRED')) {
      return new TelegramAudienceError(
        'admin_required',
        'Impossible de lister les membres : le compte opérateur doit être administrateur du canal/supergroupe.',
      );
    }
    if (message.includes('CHANNEL_PRIVATE') || message.includes('CHANNEL_INVALID')) {
      return new TelegramAudienceError(
        'channel_private',
        'Impossible d’accéder à ce groupe/canal : vérifiez que le compte opérateur en est membre.',
      );
    }
    this.logger.warn(
      { event: 'telegram.audience_unavailable', err: error },
      TelegramClientService.name,
    );
    return new TelegramAudienceError(
      'unavailable',
      'Impossible de récupérer la liste des membres de ce groupe/canal.',
    );
  }

  async getPollVoters(
    chatId: string | number,
    messageId: number,
    option: Buffer,
  ): Promise<Map<string, PollVoter> | null> {
    try {
      const message = await this.getPollMessage(chatId, messageId);
      if (!message || !(message.media instanceof Api.MessageMediaPoll)) return null;
      if (!message.media.poll.publicVoters) {
        this.logger.debug(
          { event: 'poll.anonymous', messageId },
          TelegramClientService.name,
        );
        return null;
      }
      return await this.collectPollVoters(chatId, messageId, option);
    } catch (error) {
      this.logger.warn(
        { event: 'poll.voters_unavailable', messageId, err: error },
        TelegramClientService.name,
      );
      return null;
    }
  }

  /**
   * Union des votants de toutes les options d'un sondage non anonyme.
   * `null` si le sondage est anonyme ou si une option est incomplète.
   */
  async getPollVotersAll(
    chatId: string | number,
    messageId: number,
    options: Buffer[],
  ): Promise<Map<string, PollVoter> | null> {
    try {
      const message = await this.getPollMessage(chatId, messageId);
      if (!message || !(message.media instanceof Api.MessageMediaPoll)) return null;
      if (!message.media.poll.publicVoters) {
        this.logger.debug(
          { event: 'poll.anonymous', messageId },
          TelegramClientService.name,
        );
        return null;
      }

      const voters = new Map<string, PollVoter>();
      for (const option of options) {
        const optionVoters = await this.collectPollVoters(chatId, messageId, option);
        if (!optionVoters) return null;
        for (const [id, profile] of optionVoters) voters.set(id, profile);
      }
      return voters;
    } catch (error) {
      this.logger.warn(
        { event: 'poll.voters_unavailable', messageId, err: error },
        TelegramClientService.name,
      );
      return null;
    }
  }

  private async collectPollVoters(
    chatId: string | number,
    messageId: number,
    option: Buffer,
  ): Promise<Map<string, PollVoter> | null> {
    const client = this.getClient();
    const voters = new Map<string, PollVoter>();
    let offset: string | undefined;
    let complete = false;
    for (let page = 0; page < 50; page += 1) {
      const result = await client.invoke(
        new Api.messages.GetPollVotes({
          peer: chatId,
          id: messageId,
          option,
          limit: 100,
          offset,
        }),
      );
      if (!(result instanceof Api.messages.VotesList)) break;

      const users = new Map(
        result.users
          .filter((user): user is Api.User => user instanceof Api.User)
          .map((user) => [user.id.toString(), user]),
      );
      for (const vote of result.votes) {
        if (!(vote.peer instanceof Api.PeerUser)) continue;
        const id = vote.peer.userId.toString();
        const user = users.get(id);
        voters.set(id, {
          displayName: user ? this.userName(user) : null,
          username: user?.username ?? null,
        });
      }
      if (!result.nextOffset) {
        complete = true;
        break;
      }
      offset = result.nextOffset;
    }
    if (!complete) {
      this.logger.warn(
        { event: 'poll.voters_incomplete', messageId },
        TelegramClientService.name,
      );
      return null;
    }
    return voters;
  }
}
