//! Construction et troncature des réponses de commande.

use std::path::PathBuf;

use serde::Serialize;

use crate::domain::Entity;
use crate::telegram::utf16::{truncate_entities, truncate_utf16, utf16_len};

/// Limite Telegram d'un message (unités UTF-16).
pub const TELEGRAM_TEXT_LIMIT: usize = 4096;
/// Marge de sécurité appliquée aux réponses de commande (identique au legacy).
pub const REPLY_TEXT_LIMIT: usize = TELEGRAM_TEXT_LIMIT - 96;
const ELLIPSIS: &str = "…";

/// Fichier joint à une réponse de commande (export CSV par exemple).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CommandFile {
    pub path: PathBuf,
    pub name: String,
}

/// Réponse d'une commande : texte, entités alignées et fichier optionnel.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CommandReply {
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub entities: Vec<Entity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<CommandFile>,
}

impl CommandReply {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            entities: Vec::new(),
            file: None,
        }
    }

    pub fn with_entities(text: impl Into<String>, entities: Vec<Entity>) -> Self {
        Self {
            text: text.into(),
            entities,
            file: None,
        }
    }
}

impl From<&str> for CommandReply {
    fn from(text: &str) -> Self {
        Self::text(text)
    }
}

impl From<String> for CommandReply {
    fn from(text: String) -> Self {
        Self::text(text)
    }
}

/// Construit un message tout en gardant les entités alignées sur ses offsets UTF-16.
#[derive(Debug, Default)]
pub struct TextBuilder {
    buffer: String,
    entities: Vec<Entity>,
}

impl TextBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ajoute du texte sans retour à la ligne.
    pub fn push(mut self, text: impl AsRef<str>) -> Self {
        self.buffer.push_str(text.as_ref());
        self
    }

    /// Ajoute une ligne terminée par un retour à la ligne.
    pub fn line(mut self, text: impl AsRef<str>) -> Self {
        self.buffer.push_str(text.as_ref());
        self.buffer.push('\n');
        self
    }

    /// Ajoute une ligne vide.
    pub fn blank_line(self) -> Self {
        self.line("")
    }

    /// Ajoute un texte cliquable et son entité `MessageEntityTextUrl`.
    pub fn link(mut self, text: impl AsRef<str>, url: impl Into<String>) -> Self {
        let text = text.as_ref();
        let offset = i32::try_from(utf16_len(&self.buffer)).unwrap_or(i32::MAX);
        let length = i32::try_from(utf16_len(text)).unwrap_or(i32::MAX);
        self.entities.push(
            Entity::new("MessageEntityTextUrl", offset, length).with_extra("url", url.into()),
        );
        self.buffer.push_str(text);
        self
    }

    /// Ajoute un libellé cliquable seulement si une URL est disponible.
    pub fn push_label(self, text: impl AsRef<str>, url: Option<&str>) -> Self {
        match url {
            Some(url) => self.link(text, url.to_owned()),
            None => self.push(text),
        }
    }

    /// Ajoute une autre réponse et décale ses entités.
    pub fn append(mut self, reply: CommandReply) -> Self {
        let shift = i32::try_from(utf16_len(&self.buffer)).unwrap_or(i32::MAX);
        self.buffer.push_str(&reply.text);
        for mut entity in reply.entities {
            entity.offset = entity.offset.saturating_add(shift);
            self.entities.push(entity);
        }
        self
    }

    /// Termine la construction et retire les retours à la ligne finaux.
    pub fn build(self) -> CommandReply {
        CommandReply {
            text: self.buffer.trim_end_matches('\n').to_owned(),
            entities: self.entities,
            file: None,
        }
    }
}

/// Tronque une réponse au-delà de `limit` unités UTF-16 et retire les entités hors coupe.
pub fn truncate_reply(reply: CommandReply, limit: usize) -> CommandReply {
    if utf16_len(&reply.text) <= limit {
        return reply;
    }
    let keep = limit.saturating_sub(1);
    let (prefix, _) = truncate_utf16(&reply.text, keep);
    let text = format!("{prefix}{ELLIPSIS}");
    let length = utf16_len(&text);
    let mut entities = reply.entities;
    truncate_entities(&mut entities, length);
    CommandReply {
        text,
        entities,
        file: reply.file,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_even_without_entities() {
        let reply = TextBuilder::new().line("Rien à signaler").build();
        assert_eq!(reply.text, "Rien à signaler");
        assert!(reply.entities.is_empty());
    }

    #[test]
    fn tracks_link_offsets_across_lines() {
        let reply = TextBuilder::new()
            .line("Envois (2) :")
            .link("Alice", "https://t.me/alice")
            .line(" — DONE")
            .link("Bob", "tg://user?id=43")
            .line(" — EN_ATTENTE")
            .build();
        assert_eq!(reply.text, "Envois (2) :\nAlice — DONE\nBob — EN_ATTENTE");
        assert_eq!(reply.entities.len(), 2);
        let alice = utf16_len("Envois (2) :\n");
        assert_eq!(reply.entities[0].class_name, "MessageEntityTextUrl");
        assert_eq!(reply.entities[0].offset, i32::try_from(alice).unwrap());
        assert_eq!(reply.entities[0].length, 5);
        assert_eq!(
            reply.entities[0].string_field("url"),
            Some("https://t.me/alice")
        );
        let bob = utf16_len("Envois (2) :\nAlice — DONE\n");
        assert_eq!(reply.entities[1].offset, i32::try_from(bob).unwrap());
        assert_eq!(reply.entities[1].length, 3);
        assert_eq!(
            reply.entities[1].string_field("url"),
            Some("tg://user?id=43")
        );
    }

    #[test]
    fn offsets_are_utf16_units_with_emoji() {
        let reply = TextBuilder::new()
            .push("a😀")
            .link("cible", "https://example.org")
            .build();
        assert_eq!(reply.text, "a😀cible");
        assert_eq!(reply.entities[0].offset, 3);
        assert_eq!(reply.entities[0].length, 5);
    }

    #[test]
    fn push_label_links_only_with_url() {
        let reply = TextBuilder::new()
            .push_label("Alice", Some("https://t.me/alice"))
            .push(" ")
            .push_label("Bob", None)
            .build();
        assert_eq!(reply.text, "Alice Bob");
        assert_eq!(reply.entities.len(), 1);
        assert_eq!(reply.entities[0].offset, 0);
    }

    #[test]
    fn appends_reply_and_shifts_entities() {
        let inner = TextBuilder::new()
            .link("Alice", "https://t.me/alice")
            .build();
        let reply = TextBuilder::new().line("Header").append(inner).build();
        assert_eq!(reply.text, "Header\nAlice");
        assert_eq!(reply.entities[0].offset, 7);
        assert_eq!(reply.entities[0].length, 5);
    }

    #[test]
    fn truncates_long_text_and_drops_entities_past_cut() {
        let builder = TextBuilder::new().link("Début", "https://t.me/a");
        let builder = builder.push("x".repeat(TELEGRAM_TEXT_LIMIT));
        let builder = builder.link("Fin", "https://t.me/b");
        let reply = truncate_reply(builder.build(), REPLY_TEXT_LIMIT);
        assert!(utf16_len(&reply.text) <= REPLY_TEXT_LIMIT);
        assert!(reply.text.ends_with(ELLIPSIS));
        assert_eq!(reply.entities.len(), 1);
        assert_eq!(
            reply.entities[0].string_field("url"),
            Some("https://t.me/a")
        );
    }

    #[test]
    fn leaves_short_replies_untouched() {
        let reply = CommandReply::text("court");
        assert_eq!(truncate_reply(reply.clone(), REPLY_TEXT_LIMIT), reply);
    }

    #[test]
    fn command_reply_serializes_entities_and_skips_empty_fields() {
        let plain = CommandReply::text("ok");
        let value = serde_json::to_value(&plain).unwrap();
        assert_eq!(value["text"], "ok");
        assert!(value.get("entities").is_none());
        assert!(value.get("file").is_none());

        let linked = TextBuilder::new()
            .link("Alice", "https://t.me/alice")
            .build();
        let value = serde_json::to_value(&linked).unwrap();
        assert_eq!(value["entities"][0]["className"], "MessageEntityTextUrl");
        assert_eq!(value["entities"][0]["url"], "https://t.me/alice");
    }
    #[test]
    fn truncation_keeps_limits_and_entities_in_bounds_for_varied_inputs() {
        let samples = [
            "",
            "a",
            "é😀中文",
            "ligne\n\nsuite",
            &"x".repeat(REPLY_TEXT_LIMIT + 50),
            &"😀".repeat(3_000),
        ];
        for sample in samples {
            for link_first in [true, false] {
                let builder = if link_first {
                    TextBuilder::new()
                        .link("Début", "https://t.me/a")
                        .push(sample)
                } else {
                    TextBuilder::new()
                        .push(sample)
                        .link("Fin", "https://t.me/b")
                };
                let reply = truncate_reply(builder.build(), REPLY_TEXT_LIMIT);
                let length = utf16_len(&reply.text);
                assert!(length <= REPLY_TEXT_LIMIT, "longueur {length}");
                for entity in &reply.entities {
                    let start = usize::try_from(entity.offset).unwrap();
                    let end = start + usize::try_from(entity.length).unwrap();
                    assert!(
                        end <= length,
                        "entité hors bornes : {start}..{end} > {length}"
                    );
                }
            }
        }
    }
}
