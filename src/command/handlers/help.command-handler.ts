import { Injectable } from '@nestjs/common';
import { CommandHandler } from '../command.handler';
import { CommandName } from '../command.parser';

export const HELP_TEXT = [
  'Commandes disponibles :',
  '',
  '.rappel (en réponse à une option) - Sélectionne le rappel courant.',
  '.rappel list - Liste les rappels disponibles.',
  '.rappel users - Liste les utilisateurs et l’état de leurs envois.',
  '.rappel select <n> - Sélectionne un rappel de la liste.',
  '.rappel status - Affiche l’état du rappel courant et l’envoi de chaque utilisateur.',
  '.rappel forget - Oublie le rappel courant et annule ses envois.',
  '.rappel delete - Supprime définitivement le rappel courant et toutes ses données.',
  '.rappel msg <message> - Définit le message du rappel.',
  '.rappel send - Envoie le rappel en DM à chaque votant.',
  '.rappel planifier <date ISO> - Planifie les DM pour chaque votant.',
  '.rappel set <état> - Définit l’état de l’option (EN_ATTENTE, SCHEDULED, EN_COURS, FERME).',
  '.sondage (en réponse au message du sondage) - Sélectionne le sondage à relancer.',
  '.sondage list | .sondage select <n> - Liste et sélectionne les campagnes.',
  '.sondage msg <message> - Définit le message de relance.',
  '.sondage send - Relance les membres qui n’ont voté pour aucune option.',
  '.sondage status | .sondage users [page] - Affiche l’avancement et les destinataires.',
  '.sondage history - Affiche l’historique des lancements.',
  '.sondage retry - Reprend les envois en échec.',
  '.sondage export - Exporte les destinataires et statuts en CSV.',
  '.sondage stop | .sondage delete - Arrête ou supprime la campagne.',
  '.uncible (en réponse à une option) - Désactive le rappel de cette option pour vous.',
  '.group <chat_id> - Définit le groupe cible des actions.',
  '.help - Affiche cette aide.',
].join('\n');

@Injectable()
export class HelpCommandHandler implements CommandHandler {
  readonly command: CommandName = 'help';

  async execute(): Promise<string> {
    return HELP_TEXT;
  }
}
