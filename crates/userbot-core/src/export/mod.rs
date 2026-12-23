//! Exports de fichiers (contacts vCard 4.0, futurs exports CSV).
//!
//! La sérialisation est pure (sans réseau) ; l'écriture disque passe par [`ExportFiles`]
//! qui applique le répertoire injecté, le nom horodaté et la purge de rétention.

pub mod enrich;
pub mod files;
pub mod vcard;

pub use enrich::{DEFAULT_MAX_GROUPS, EnrichmentOptions, EnrichmentReport, enrich_contacts};
pub use files::ExportFiles;
pub use vcard::{
    BIO_MAX_CHARS, ContactSelection, ParsedVCard, PostalAddress, VCARD_VERSION, VCardContact,
    contacts_from_profiles, contacts_from_telegram, escape_text, fold_line, normalize_bio,
    normalize_phone, parse_vcards, render_contact, render_file, render_file_bytes,
    uid_for_telegram_id,
};
