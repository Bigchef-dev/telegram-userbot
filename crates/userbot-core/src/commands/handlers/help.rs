//! Commande `.help`.

use async_trait::async_trait;

use crate::commands::handler::{CommandContext, CommandHandler};
use crate::commands::parser::{CommandName, ParsedCommand};
use crate::commands::reply::CommandReply;
use crate::error::CoreError;

/// Texte d'aide affiché par `.help`.
pub const HELP_TEXT: &str = "\
Commandes disponibles :

Rappels
.rappel — en réponse à une option : sélectionne le rappel courant
.rappel list — liste les rappels disponibles
.rappel select <n> — sélectionne un rappel de la liste
.rappel users — liste les utilisateurs et l’état de leurs envois
.rappel status — état du rappel courant et envoi de chaque utilisateur
.rappel msg <message> — définit le message du rappel
.rappel send — envoie le rappel en DM à chaque votant
.rappel planifier <quand> — planifie les DM pour chaque votant
  (ex. 18h30, demain 9h, 24/12 18h30, 2026-12-24T18:00Z)
.rappel set <état> — état de l’option : EN_ATTENTE, SCHEDULED, EN_COURS ou FERME
.rappel forget — oublie le rappel courant et annule ses envois
.rappel delete — supprime définitivement le rappel courant et toutes ses données

Sondages
.sondage — en réponse au message du sondage : sélectionne le sondage à relancer
.sondage list — liste les campagnes
.sondage select <n> — sélectionne une campagne de la liste
.sondage msg <message> — définit le message de relance
.sondage send — relance les membres qui n’ont voté pour aucune option
.sondage status — avancement de la campagne
.sondage users [page] — destinataires de la dernière relance
.sondage history — historique des lancements
.sondage retry — reprend les envois en échec
.sondage export — exporte les destinataires et statuts en CSV
.sondage stop — arrête la campagne en cours
.sondage delete — supprime la campagne et toutes ses données

Divers
.uncible — en réponse à une option : désactive le rappel de cette option pour vous
.help — affiche cette aide";

/// Handler de `.help` : retourne le texte d'aide statique, sans tenir compte des arguments.
pub struct HelpCommandHandler;

#[async_trait]
impl CommandHandler for HelpCommandHandler {
    fn command(&self) -> CommandName {
        CommandName::Help
    }

    async fn execute(
        &self,
        _command: &ParsedCommand,
        _context: &CommandContext,
    ) -> Result<CommandReply, CoreError> {
        Ok(CommandReply::text(HELP_TEXT))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::reply::REPLY_TEXT_LIMIT;
    use crate::domain::{ChatId, MessageId, TelegramUserId};
    use crate::telegram::utf16::utf16_len;

    #[test]
    fn help_text_fits_a_single_telegram_message() {
        assert!(utf16_len(HELP_TEXT) <= REPLY_TEXT_LIMIT);
        assert!(!HELP_TEXT.contains(".group"));
        assert!(!HELP_TEXT.contains(".option"));
        assert!(HELP_TEXT.contains(".help"));
        assert!(HELP_TEXT.contains(".rappel"));
        assert!(HELP_TEXT.contains(".sondage"));
        assert!(HELP_TEXT.contains(".uncible"));
    }

    #[tokio::test]
    async fn returns_help_text_regardless_of_arguments() {
        let handler = HelpCommandHandler;
        let command = ParsedCommand {
            name: CommandName::Help,
            args: vec!["inutile".to_owned()],
            raw_args: "inutile".to_owned(),
        };
        let context = CommandContext {
            user_id: TelegramUserId(1),
            chat_id: ChatId(2),
            message_id: MessageId(3),
            reply: None,
            entities: Vec::new(),
            raw_text: String::new(),
        };
        let reply = handler.execute(&command, &context).await.unwrap();
        assert_eq!(reply.text, HELP_TEXT);
        assert!(reply.entities.is_empty());
        assert!(reply.file.is_none());
    }
}
