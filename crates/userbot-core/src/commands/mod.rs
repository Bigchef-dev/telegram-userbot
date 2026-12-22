//! Commandes utilisateur reçues par message Telegram (`.help`, `.rappel`, …).

pub mod handler;
pub mod handlers;
pub mod parser;
pub mod reply;
pub mod service;

pub use handler::{CommandContext, CommandHandler};
pub use handlers::{
    HELP_TEXT, HelpCommandHandler, MISSING_TIME_TEXT, RAPPEL_USAGE, ReminderCommandHandler,
    SET_USAGE, UNCIBLE_USAGE, UncibleCommandHandler,
};
pub use parser::{CommandName, ParsedCommand, parse};
pub use reply::{
    CommandFile, CommandReply, REPLY_TEXT_LIMIT, TELEGRAM_TEXT_LIMIT, TextBuilder, truncate_reply,
};
pub use service::{COMMAND_ERROR_TEXT, CommandService, UNKNOWN_COMMAND_TEXT};
