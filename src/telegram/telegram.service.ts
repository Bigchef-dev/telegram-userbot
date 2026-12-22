import { Injectable, Logger, OnModuleInit } from '@nestjs/common';
import { NewMessage, NewMessageEvent } from 'teleproto/events';
import { CommandService } from '../command/command.service';
import { toCommandReply, truncateReply } from '../command/command.reply';
import { deserializeEntities } from '../command/entity.util';
import { TelegramClientService } from './telegram-client.service';

@Injectable()
export class TelegramService implements OnModuleInit {
  private readonly logger = new Logger(TelegramService.name);

  constructor(
    private readonly clientService: TelegramClientService,
    private readonly commands: CommandService,
  ) {}

  onModuleInit(): void {
    if (!this.clientService.connected) {
      this.logger.warn(
        { event: 'telegram.listener_disabled', reason: 'not_connected' },
        TelegramService.name,
      );
      return;
    }
    this.clientService
      .getClient()
      .addEventHandler(this.handleNewMessage, new NewMessage({ outgoing: true }));
    this.logger.log({ event: 'telegram.listener_started' }, TelegramService.name);
  }

  private readonly handleNewMessage = async (event: NewMessageEvent): Promise<void> => {
    // rawText : texte brut, cohérent avec les offsets des entités Telegram.
    const text = (event.message.rawText ?? event.message.text ?? '').trim();
    if (!text.startsWith('.')) return;

    const senderId = event.message.senderId;
    const chatId = event.message.chatId ?? senderId;
    if (!senderId || !chatId) {
      this.logger.warn(
        { event: 'command.ignored', reason: 'missing_sender_or_chat' },
        TelegramService.name,
      );
      return;
    }

    const reply = truncateReply(
      toCommandReply(await this.commands.dispatch(text, BigInt(senderId.toString()), event)),
    );
    if (reply.file) {
      await this.clientService.sendFile(
        chatId.toString(),
        reply.file.path,
        reply.text,
        event.message.id,
      );
      return;
    }
    await this.clientService.sendMessage(chatId.toString(), reply.text, {
      replyTo: event.message.id,
      entities: deserializeEntities(reply.entities),
      linkPreview: false,
    });
  };
}
