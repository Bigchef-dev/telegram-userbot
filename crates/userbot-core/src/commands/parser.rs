//! Analyse des messages de commande (`.rappel`, `.sondage`, `.uncible`, `.help`).

use serde::{Deserialize, Serialize};

/// Commandes reconnues par le parser.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommandName {
    Rappel,
    Sondage,
    Uncible,
    Help,
}

impl CommandName {
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "rappel" => Some(Self::Rappel),
            "sondage" => Some(Self::Sondage),
            "uncible" => Some(Self::Uncible),
            "help" => Some(Self::Help),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rappel => "rappel",
            Self::Sondage => "sondage",
            Self::Uncible => "uncible",
            Self::Help => "help",
        }
    }
}

/// Commande analysée.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedCommand {
    pub name: CommandName,
    /// Arguments découpés sur les espaces.
    pub args: Vec<String>,
    /// Arguments bruts, retours à la ligne et espaces internes préservés.
    pub raw_args: String,
}

/// Analyse un message `.nom [arguments]`.
///
/// Le point initial est obligatoire ; le nom est insensible à la casse. Retourne `None` si
/// la syntaxe ou le nom de commande ne correspondent à rien.
pub fn parse(input: &str) -> Option<ParsedCommand> {
    let trimmed = input.trim();
    let body = trimmed.strip_prefix('.')?;
    let name_end = body
        .find(|character: char| !character.is_ascii_alphabetic())
        .unwrap_or(body.len());
    let name = &body[..name_end];
    if name.is_empty() {
        return None;
    }
    let rest = &body[name_end..];
    match rest.chars().next() {
        None => {}
        Some(character) if character.is_whitespace() => {}
        Some(_) => return None,
    }
    let raw_args = rest.trim().to_owned();
    let args = if raw_args.is_empty() {
        Vec::new()
    } else {
        raw_args.split_whitespace().map(ToOwned::to_owned).collect()
    };
    Some(ParsedCommand {
        name: CommandName::parse(name)?,
        args,
        raw_args,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_command_without_arguments() {
        assert_eq!(
            parse(".rappel"),
            Some(ParsedCommand {
                name: CommandName::Rappel,
                args: Vec::new(),
                raw_args: String::new(),
            })
        );
        assert_eq!(
            parse(".help"),
            Some(ParsedCommand {
                name: CommandName::Help,
                args: Vec::new(),
                raw_args: String::new(),
            })
        );
    }

    #[test]
    fn parses_arguments() {
        assert_eq!(
            parse(".rappel msg Bonjour tout le monde"),
            Some(ParsedCommand {
                name: CommandName::Rappel,
                args: vec![
                    "msg".to_owned(),
                    "Bonjour".to_owned(),
                    "tout".to_owned(),
                    "le".to_owned(),
                    "monde".to_owned(),
                ],
                raw_args: "msg Bonjour tout le monde".to_owned(),
            })
        );
        assert_eq!(
            parse(".sondage status"),
            Some(ParsedCommand {
                name: CommandName::Sondage,
                args: vec!["status".to_owned()],
                raw_args: "status".to_owned(),
            })
        );
    }

    #[test]
    fn preserves_multiline_raw_arguments() {
        let text = "msg Bonjour,\nvoici le lien : https://example.com/a?b=1\nÀ demain !";
        let parsed = parse(&format!(".rappel {text}")).unwrap();
        assert_eq!(parsed.name, CommandName::Rappel);
        assert_eq!(parsed.raw_args, text);
        assert_eq!(parsed.args[0], "msg");
        assert!(
            parsed
                .args
                .contains(&"https://example.com/a?b=1".to_owned())
        );
    }

    #[test]
    fn name_is_case_insensitive() {
        assert_eq!(parse(".HELP").unwrap().name, CommandName::Help);
        assert_eq!(parse(".Rappel List").unwrap().name, CommandName::Rappel);
    }

    #[test]
    fn rejects_unknown_or_malformed_input() {
        // `.option` et `.group` ne font plus partie des commandes reconnues.
        assert_eq!(parse(".option 12345 2"), None);
        assert_eq!(parse(".group -100123"), None);
        assert_eq!(parse("help"), None);
        assert_eq!(parse("."), None);
        assert_eq!(parse(".123"), None);
        assert_eq!(parse(".help,"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn trims_surrounding_whitespace() {
        let parsed = parse("  .help   ").unwrap();
        assert_eq!(parsed.name, CommandName::Help);
        assert!(parsed.args.is_empty());
        assert_eq!(parsed.raw_args, "");
    }
}
