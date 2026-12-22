use grammers_client::tl;
use serde_json::Value;

use crate::domain::Entity;

fn text_of(value: &tl::enums::TextWithEntities) -> String {
    match value {
        tl::enums::TextWithEntities::Entities(text) => text.text.clone(),
    }
}

pub fn entity_from_grammers(entity: &tl::enums::MessageEntity) -> Entity {
    use tl::enums::MessageEntity as E;

    let (class_name, mut extra): (&str, serde_json::Map<String, Value>) = match entity {
        E::Unknown(_) => ("MessageEntityUnknown", Default::default()),
        E::Mention(_) => ("MessageEntityMention", Default::default()),
        E::Hashtag(_) => ("MessageEntityHashtag", Default::default()),
        E::BotCommand(_) => ("MessageEntityBotCommand", Default::default()),
        E::Url(_) => ("MessageEntityUrl", Default::default()),
        E::Email(_) => ("MessageEntityEmail", Default::default()),
        E::Bold(_) => ("MessageEntityBold", Default::default()),
        E::Italic(_) => ("MessageEntityItalic", Default::default()),
        E::Code(_) => ("MessageEntityCode", Default::default()),
        E::Pre(pre) => (
            "MessageEntityPre",
            serde_json::Map::from_iter([("language".into(), Value::String(pre.language.clone()))]),
        ),
        E::TextUrl(text_url) => (
            "MessageEntityTextUrl",
            serde_json::Map::from_iter([("url".into(), Value::String(text_url.url.clone()))]),
        ),
        E::MentionName(mention) => (
            "MessageEntityMentionName",
            serde_json::Map::from_iter([(
                "userId".into(),
                Value::String(mention.user_id.to_string()),
            )]),
        ),
        E::InputMessageEntityMentionName(mention) => {
            let user_id = match &mention.user_id {
                tl::enums::InputUser::User(user) => user.user_id,
                _ => 0,
            };
            (
                "MessageEntityMentionName",
                serde_json::Map::from_iter([("userId".into(), Value::String(user_id.to_string()))]),
            )
        }
        E::Phone(_) => ("MessageEntityPhone", Default::default()),
        E::Cashtag(_) => ("MessageEntityCashtag", Default::default()),
        E::Underline(_) => ("MessageEntityUnderline", Default::default()),
        E::Strike(_) => ("MessageEntityStrike", Default::default()),
        E::BankCard(_) => ("MessageEntityBankCard", Default::default()),
        E::Spoiler(_) => ("MessageEntitySpoiler", Default::default()),
        E::CustomEmoji(custom) => (
            "MessageEntityCustomEmoji",
            serde_json::Map::from_iter([(
                "documentId".into(),
                Value::String(custom.document_id.to_string()),
            )]),
        ),
        E::Blockquote(blockquote) => (
            "MessageEntityBlockquote",
            serde_json::Map::from_iter([("collapsed".into(), Value::Bool(blockquote.collapsed))]),
        ),
        E::FormattedDate(_) => ("MessageEntityFormattedDate", Default::default()),
        E::DiffInsert(_) => ("MessageEntityDiffInsert", Default::default()),
        E::DiffReplace(_) => ("MessageEntityDiffReplace", Default::default()),
        E::DiffDelete(_) => ("MessageEntityDiffDelete", Default::default()),
        E::TonAddress(_) => ("MessageEntityTonAddress", Default::default()),
    };

    Entity {
        class_name: class_name.to_owned(),
        offset: entity.offset(),
        length: entity.length(),
        extra: std::mem::take(&mut extra),
    }
}

pub fn entities_from_grammers(entities: Option<&Vec<tl::enums::MessageEntity>>) -> Vec<Entity> {
    entities
        .map(|list| list.iter().map(entity_from_grammers).collect())
        .unwrap_or_default()
}

fn required_i64(entity: &Entity, key: &str) -> Option<i64> {
    entity.integer_field(key)
}

fn required_string(entity: &Entity, key: &str) -> Option<String> {
    entity.string_field(key).map(ToOwned::to_owned)
}

pub fn entity_to_grammers(entity: &Entity) -> Option<tl::enums::MessageEntity> {
    use tl::enums::MessageEntity as E;

    let offset = entity.offset;
    let length = entity.length;
    match entity.class_name.as_str() {
        "MessageEntityBold" => Some(E::Bold(tl::types::MessageEntityBold { offset, length })),
        "MessageEntityItalic" => Some(E::Italic(tl::types::MessageEntityItalic { offset, length })),
        "MessageEntityUnderline" => Some(E::Underline(tl::types::MessageEntityUnderline {
            offset,
            length,
        })),
        "MessageEntityStrike" => Some(E::Strike(tl::types::MessageEntityStrike { offset, length })),
        "MessageEntityCode" => Some(E::Code(tl::types::MessageEntityCode { offset, length })),
        "MessageEntityPre" => Some(E::Pre(tl::types::MessageEntityPre {
            offset,
            length,
            language: entity
                .string_field("language")
                .unwrap_or_default()
                .to_owned(),
        })),
        "MessageEntityTextUrl" => Some(E::TextUrl(tl::types::MessageEntityTextUrl {
            offset,
            length,
            url: required_string(entity, "url")?,
        })),
        "MessageEntityMentionName" => Some(E::MentionName(tl::types::MessageEntityMentionName {
            offset,
            length,
            user_id: required_i64(entity, "userId")?,
        })),
        "MessageEntityMention" => Some(E::Mention(tl::types::MessageEntityMention {
            offset,
            length,
        })),
        "MessageEntityHashtag" => Some(E::Hashtag(tl::types::MessageEntityHashtag {
            offset,
            length,
        })),
        "MessageEntityBotCommand" => Some(E::BotCommand(tl::types::MessageEntityBotCommand {
            offset,
            length,
        })),
        "MessageEntityUrl" => Some(E::Url(tl::types::MessageEntityUrl { offset, length })),
        "MessageEntityEmail" => Some(E::Email(tl::types::MessageEntityEmail { offset, length })),
        "MessageEntityPhone" => Some(E::Phone(tl::types::MessageEntityPhone { offset, length })),
        "MessageEntityCashtag" => Some(E::Cashtag(tl::types::MessageEntityCashtag {
            offset,
            length,
        })),
        "MessageEntityBankCard" => Some(E::BankCard(tl::types::MessageEntityBankCard {
            offset,
            length,
        })),
        "MessageEntitySpoiler" => Some(E::Spoiler(tl::types::MessageEntitySpoiler {
            offset,
            length,
        })),
        "MessageEntityCustomEmoji" => Some(E::CustomEmoji(tl::types::MessageEntityCustomEmoji {
            offset,
            length,
            document_id: required_i64(entity, "documentId")?,
        })),
        "MessageEntityBlockquote" => Some(E::Blockquote(tl::types::MessageEntityBlockquote {
            collapsed: entity
                .extra
                .get("collapsed")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            offset,
            length,
        })),
        _ => None,
    }
}

pub fn entities_to_grammers(entities: &[Entity]) -> Vec<tl::enums::MessageEntity> {
    entities.iter().filter_map(entity_to_grammers).collect()
}

#[allow(dead_code)]
pub fn poll_question_text(value: &tl::enums::TextWithEntities) -> String {
    text_of(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_stored_classname_format() {
        let json = r#"[
            {"className":"MessageEntityBold","offset":14,"length":61},
            {"className":"MessageEntityTextUrl","offset":0,"length":5,"url":"https://t.me/x"},
            {"className":"MessageEntityMentionName","offset":427,"length":5,"userId":"796436879"}
        ]"#;
        let stored: Vec<Entity> = serde_json::from_str(json).unwrap();
        assert_eq!(stored.len(), 3);
        let converted = entities_to_grammers(&stored);
        assert_eq!(converted.len(), 3);
        let back: Vec<Entity> = converted.iter().map(entity_from_grammers).collect();
        assert_eq!(back[0].class_name, "MessageEntityBold");
        assert_eq!(back[1].string_field("url"), Some("https://t.me/x"));
        assert_eq!(back[2].integer_field("userId"), Some(796436879));
    }

    #[test]
    fn stored_format_serialization_preserves_user_id_string() {
        let json = r#"{"className":"MessageEntityMentionName","offset":427,"length":5,"userId":"796436879"}"#;
        let entity: Entity = serde_json::from_str(json).unwrap();
        assert_eq!(entity.string_field("userId"), Some("796436879"));
        let serialized = serde_json::to_string(&entity).unwrap();
        let value: Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(value["className"], "MessageEntityMentionName");
        assert_eq!(value["offset"], 427);
        assert_eq!(value["length"], 5);
        assert_eq!(value["userId"], "796436879");
        assert!(value["userId"].is_string());
    }
}
