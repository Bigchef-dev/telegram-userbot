//! Sérialisation vCard 4.0 (RFC 6350) et relecture tolérante.
//!
//! Règles appliquées : UTF-8 sans BOM, retours à la ligne CRLF, repli des lignes au-delà
//! de 75 octets (`\r\n` + espace), `VERSION:4.0`, `FN` obligatoire, `N` à 5 composants,
//! `UID` stable, `TEL` en URI `tel:` E.164, échappement `\,` `\;` `\\` `\n`, `REV` en UTC
//! basique. Aucun champ propriétaire (`X-…`, `itemN.`) ni photo base64 n'est émis.

use std::collections::{BTreeMap, HashSet};

use crate::domain::{Profile, TelegramContact, TelegramUserId};
use crate::time::TimestampMillis;

/// Version vCard émise (une seule par fichier).
pub const VCARD_VERSION: &str = "4.0";
/// Limite d'octets d'une ligne physique avant repli (RFC 6350).
pub const FOLD_OCTETS: usize = 75;
const CRLF: &str = "\r\n";

/// Adresse postale structurée : les 7 composants vCard dans l'ordre
/// `boîte;extension;rue;ville;région;code postal;pays`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PostalAddress {
    pub po_box: Option<String>,
    pub extended: Option<String>,
    pub street: Option<String>,
    pub locality: Option<String>,
    pub region: Option<String>,
    pub postal_code: Option<String>,
    pub country: Option<String>,
    /// Type vCard (`home`, `work`) ; `work` par défaut quand absent.
    pub kind: Option<String>,
}

impl PostalAddress {
    fn render(&self) -> String {
        let component = |value: &Option<String>| escape_text(value.as_deref().unwrap_or("").trim());
        let components = [
            component(&self.po_box),
            component(&self.extended),
            component(&self.street),
            component(&self.locality),
            component(&self.region),
            component(&self.postal_code),
            component(&self.country),
        ]
        .join(";");
        let kind = self
            .kind
            .as_deref()
            .map(str::trim)
            .filter(|kind| !kind.is_empty())
            .unwrap_or("work");
        format!("ADR;TYPE={kind}:{components}")
    }
}

/// Contact prêt à être sérialisé en vCard 4.0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VCardContact {
    pub uid: String,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub display_name: Option<String>,
    /// Numéro déjà normalisé en E.164 (`+33612345678`).
    pub phone: Option<String>,
    pub email: Option<String>,
    pub username: Option<String>,
    pub telegram_id: Option<i64>,
    pub organization: Option<String>,
    pub address: Option<PostalAddress>,
    /// Bio Telegram (`UserFull.about`), rendue dans `NOTE` avant le lien Telegram.
    pub bio: Option<String>,
    /// Titres des groupes en commun avec l'opérateur, rendus en `CATEGORIES`.
    pub common_groups: Vec<String>,
    pub note: Option<String>,
    /// URL de photo uniquement (jamais de base64 embarqué).
    pub photo_url: Option<String>,
    pub rev: TimestampMillis,
}

impl VCardContact {
    /// Construit un contact depuis une entrée du carnet d'adresses Telegram.
    pub fn from_telegram(contact: &TelegramContact, rev: TimestampMillis) -> Self {
        let first_name = non_empty(contact.first_name.as_deref());
        let last_name = non_empty(contact.last_name.as_deref());
        let username = sanitize_username(contact.username.as_deref());
        let display_name = join_name(first_name.as_deref(), last_name.as_deref());
        let phone = contact.phone.as_deref().and_then(normalize_phone);
        Self {
            uid: uid_for_telegram_id(contact.user_id.0),
            first_name,
            last_name,
            display_name,
            phone,
            email: None,
            username,
            telegram_id: Some(contact.user_id.0),
            organization: None,
            address: None,
            bio: None,
            common_groups: Vec::new(),
            note: Some(format!("Telegram tg://user?id={}", contact.user_id.0)),
            photo_url: None,
            rev,
        }
    }

    /// Construit un contact depuis un profil Telegram (audience de chat, votants).
    pub fn from_profile(user_id: TelegramUserId, profile: &Profile, rev: TimestampMillis) -> Self {
        let display_name = non_empty(profile.display_name.as_deref());
        let (first_name, last_name) = split_display_name(display_name.as_deref());
        Self {
            uid: uid_for_telegram_id(user_id.0),
            first_name,
            last_name,
            display_name,
            phone: None,
            email: None,
            username: sanitize_username(profile.username.as_deref()),
            telegram_id: Some(user_id.0),
            organization: None,
            address: None,
            bio: None,
            common_groups: Vec::new(),
            note: Some(format!("Telegram tg://user?id={}", user_id.0)),
            photo_url: None,
            rev,
        }
    }
}

/// Résultat d'une sélection de contacts : contacts retenus et entrées ignorées
/// (opérateur, doublons d'UID ou de téléphone).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContactSelection {
    pub contacts: Vec<VCardContact>,
    pub skipped: usize,
}

/// Sélectionne les contacts du carnet Telegram : exclut l'opérateur et les doublons
/// (même identifiant, même UID ou même téléphone normalisé), tri stable par identifiant.
pub fn contacts_from_telegram(
    contacts: &[TelegramContact],
    self_id: Option<TelegramUserId>,
    rev: TimestampMillis,
) -> ContactSelection {
    let mut ordered: Vec<&TelegramContact> = contacts.iter().collect();
    ordered.sort_by_key(|contact| contact.user_id.0);
    select(
        ordered
            .into_iter()
            .map(|contact| (contact.user_id, VCardContact::from_telegram(contact, rev))),
        self_id,
    )
}

/// Sélectionne les contacts d'une audience (participants, votants) déjà dédoublonnée par
/// identifiant, en excluant l'opérateur.
pub fn contacts_from_profiles(
    entries: &[(TelegramUserId, Profile)],
    self_id: Option<TelegramUserId>,
    rev: TimestampMillis,
) -> ContactSelection {
    let mut ordered: Vec<&(TelegramUserId, Profile)> = entries.iter().collect();
    ordered.sort_by_key(|(user_id, _)| user_id.0);
    select(
        ordered.into_iter().map(|(user_id, profile)| {
            (*user_id, VCardContact::from_profile(*user_id, profile, rev))
        }),
        self_id,
    )
}

fn select(
    entries: impl Iterator<Item = (TelegramUserId, VCardContact)>,
    self_id: Option<TelegramUserId>,
) -> ContactSelection {
    let mut seen_uids: HashSet<String> = HashSet::new();
    let mut seen_phones: HashSet<String> = HashSet::new();
    let mut selection = ContactSelection::default();
    for (user_id, contact) in entries {
        if self_id == Some(user_id) {
            selection.skipped += 1;
            continue;
        }
        let duplicate_uid = !seen_uids.insert(contact.uid.clone());
        let duplicate_phone = contact
            .phone
            .as_ref()
            .is_some_and(|phone| !seen_phones.insert(phone.clone()));
        if duplicate_uid || duplicate_phone {
            selection.skipped += 1;
            continue;
        }
        selection.contacts.push(contact);
    }
    selection
}

/// UID stable dérivé de l'identifiant Telegram (UUID v8, format personnalisé RFC 9562).
///
/// Préfixe fixe `tgramusr` + identifiant Telegram en big-endian, bits de version 8 et de
/// variante RFC 4122 : même UID d'un export à l'autre, unique par compte, sans dépendance
/// de hachage supplémentaire (pas de `sha1_smol`, donc rien à ajouter à `deny.toml`).
pub fn uid_for_telegram_id(id: i64) -> String {
    let mut bytes = [0_u8; 16];
    bytes[..8].copy_from_slice(b"tgramusr");
    bytes[8..].copy_from_slice(&(id as u64).to_be_bytes());
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(bytes).to_string()
}

/// Normalise un numéro en E.164 (`+33612345678`), ou `None` s'il n'est pas exploitable.
///
/// Accepte `+`, espaces, points, tirets, parenthèses et préfixe `00` ; refuse un numéro
/// local (commençant par `0` sans indicatif) ou hors bornes E.164 (6 à 15 chiffres).
pub fn normalize_phone(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut digits = String::new();
    let mut international = trimmed.starts_with('+');
    for character in trimmed.chars() {
        match character {
            '0'..='9' => digits.push(character),
            '+' => {}
            ' ' | '-' | '.' | '(' | ')' | '/' | '\u{00a0}' => {}
            _ => return None,
        }
    }
    if !international && digits.starts_with("00") {
        digits = digits[2..].to_owned();
        international = true;
    }
    if digits.is_empty() || digits.starts_with('0') {
        return None;
    }
    if !(6..=15).contains(&digits.len()) {
        return None;
    }
    let _ = international;
    Some(format!("+{digits}"))
}

/// Échappe une valeur texte vCard (`\\`, `,`, `;`, retour à la ligne → `\n` littéral).
pub fn escape_text(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            ',' => escaped.push_str("\\,"),
            ';' => escaped.push_str("\\;"),
            '\r' => {}
            '\n' => escaped.push_str("\\n"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// Décode une valeur texte échappée.
pub fn unescape_text(value: &str) -> String {
    let mut decoded = String::with_capacity(value.len());
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            decoded.push(character);
            continue;
        }
        match characters.next() {
            Some('n') | Some('N') => decoded.push('\n'),
            Some(other) => decoded.push(other),
            None => decoded.push('\\'),
        }
    }
    decoded
}

/// Replie une ligne logique pour qu'aucune ligne physique ne dépasse [`FOLD_OCTETS`]
/// octets, sans jamais couper un caractère UTF-8 (continuation : CRLF + espace).
pub fn fold_line(line: &str) -> String {
    let mut folded = String::with_capacity(line.len());
    let mut octets = 0usize;
    for character in line.chars() {
        let size = character.len_utf8();
        if octets + size > FOLD_OCTETS {
            folded.push_str(CRLF);
            folded.push(' ');
            octets = 1;
        }
        folded.push(character);
        octets += size;
    }
    folded
}

/// Longueur maximale de la bio reprise dans `NOTE` (caractères, pas octets).
pub const BIO_MAX_CHARS: usize = 500;

/// Bio normalisée : espaces de bord retirés, tronquée à [`BIO_MAX_CHARS`] avec `…`.
pub fn normalize_bio(bio: &str) -> String {
    let trimmed = bio.trim();
    if trimmed.chars().count() <= BIO_MAX_CHARS {
        return trimmed.to_owned();
    }
    let mut truncated: String = trimmed.chars().take(BIO_MAX_CHARS).collect();
    truncated.push('…');
    truncated
}

/// Contenu de `NOTE` : bio (si présente) puis le lien Telegram, séparés par un saut de
/// ligne (échappé en `\n` littéral au rendu).
fn compose_note(contact: &VCardContact) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(bio) = non_empty(contact.bio.as_deref()) {
        parts.push(normalize_bio(&bio));
    }
    if let Some(note) = non_empty(contact.note.as_deref()) {
        parts.push(note);
    }
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// `CATEGORIES` : titres échappés séparés par des virgules (liste texte vCard 4.0).
fn render_categories(groups: &[String]) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    let mut titles: Vec<String> = Vec::new();
    for group in groups {
        let title = group.trim();
        if title.is_empty() {
            continue;
        }
        if seen.insert(title.to_owned()) {
            titles.push(title.to_owned());
        }
    }
    titles.sort();
    if titles.is_empty() {
        return None;
    }
    Some(
        titles
            .iter()
            .map(|title| escape_text(title))
            .collect::<Vec<_>>()
            .join(","),
    )
}

/// Sérialise un contact en carte vCard 4.0 complète (CRLF, sans BOM).
pub fn render_contact(contact: &VCardContact) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push("BEGIN:VCARD".to_owned());
    lines.push(format!("VERSION:{VCARD_VERSION}"));
    lines.push(format!("UID:{}", uid_property(&contact.uid)));
    lines.push(format!("FN:{}", escape_text(&formatted_name(contact))));
    lines.push(format!("N:{}", structured_name(contact)));
    if let Some(organization) = non_empty(contact.organization.as_deref()) {
        lines.push(format!("ORG:{}", escape_text(&organization)));
    }
    if let Some(address) = &contact.address {
        lines.push(address.render());
    }
    if let Some(phone) = contact.phone.as_deref().filter(|phone| !phone.is_empty()) {
        lines.push(format!("TEL;VALUE=uri;TYPE=cell,voice:tel:{phone}"));
    }
    if let Some(email) = non_empty(contact.email.as_deref()) {
        lines.push(format!("EMAIL:{}", escape_text(&email)));
    }
    if let Some(username) = sanitize_username(contact.username.as_deref()) {
        lines.push(format!("NICKNAME:{username}"));
        lines.push(format!("URL:https://t.me/{username}"));
    }
    if let Some(photo_url) = non_empty(contact.photo_url.as_deref())
        && is_http_url(&photo_url)
    {
        lines.push(format!("PHOTO;VALUE=uri:{photo_url}"));
    }
    if let Some(categories) = render_categories(&contact.common_groups) {
        lines.push(format!("CATEGORIES:{categories}"));
    }
    if let Some(note) = compose_note(contact) {
        lines.push(format!("NOTE:{}", escape_text(&note)));
    }
    lines.push(format!("REV:{}", contact.rev.to_utc_basic()));
    lines.push("END:VCARD".to_owned());

    let mut rendered = String::new();
    for line in lines {
        rendered.push_str(&fold_line(&line));
        rendered.push_str(CRLF);
    }
    rendered
}

/// Sérialise une liste de contacts en fichier `.vcf` multi-cartes (CRLF, sans BOM).
pub fn render_file(contacts: &[VCardContact]) -> String {
    let mut rendered = String::new();
    for contact in contacts {
        rendered.push_str(&render_contact(contact));
    }
    rendered
}

/// Variante octets (UTF-8 sans BOM) pour une API en mémoire (pont mobile, partage).
pub fn render_file_bytes(contacts: &[VCardContact]) -> Vec<u8> {
    render_file(contacts).into_bytes()
}

fn uid_property(uid: &str) -> String {
    if uuid::Uuid::parse_str(uid).is_ok() {
        format!("urn:uuid:{uid}")
    } else {
        escape_text(uid)
    }
}

fn formatted_name(contact: &VCardContact) -> String {
    if let Some(name) = non_empty(contact.display_name.as_deref()) {
        return name;
    }
    if let Some(joined) = join_name(contact.first_name.as_deref(), contact.last_name.as_deref()) {
        return joined;
    }
    if let Some(username) = non_empty(contact.username.as_deref()) {
        return format!("@{username}");
    }
    if let Some(phone) = non_empty(contact.phone.as_deref()) {
        return phone;
    }
    match contact.telegram_id {
        Some(id) => format!("#{id}"),
        None => "Contact".to_owned(),
    }
}

fn structured_name(contact: &VCardContact) -> String {
    let family = escape_text(contact.last_name.as_deref().unwrap_or("").trim());
    let given = escape_text(contact.first_name.as_deref().unwrap_or("").trim());
    format!("{family};{given};;;")
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

fn join_name(first_name: Option<&str>, last_name: Option<&str>) -> Option<String> {
    let joined = [first_name, last_name]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    (!joined.is_empty()).then_some(joined)
}

/// Découpe un nom affiché en `(prénom, nom)` : le dernier mot est le nom de famille.
fn split_display_name(display_name: Option<&str>) -> (Option<String>, Option<String>) {
    let Some(name) = display_name.map(str::trim).filter(|name| !name.is_empty()) else {
        return (None, None);
    };
    match name.rsplit_once(char::is_whitespace) {
        Some((given, family)) => (non_empty(Some(given)), non_empty(Some(family.trim()))),
        None => (None, Some(name.to_owned())),
    }
}

fn sanitize_username(username: Option<&str>) -> Option<String> {
    let value = username?.trim().trim_start_matches('@');
    if value.is_empty() {
        return None;
    }
    let valid = value
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || character == '_');
    valid.then(|| value.to_owned())
}

fn is_http_url(value: &str) -> bool {
    value.starts_with("https://") || value.starts_with("http://")
}

/// Carte vCard relue : valeurs brutes (échappées) par nom de propriété, déséchappées à
/// la lecture pour que les composants structurés (`N`, `ADR`) restent découpables.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedVCard {
    properties: BTreeMap<String, Vec<String>>,
}

impl ParsedVCard {
    pub fn version(&self) -> Option<String> {
        self.first("VERSION")
    }

    pub fn first(&self, name: &str) -> Option<String> {
        self.raw(name).first().map(|value| unescape_text(value))
    }

    pub fn all(&self, name: &str) -> Vec<String> {
        self.raw(name)
            .iter()
            .map(|value| unescape_text(value))
            .collect()
    }

    pub fn contains(&self, name: &str) -> bool {
        self.properties.contains_key(name)
    }

    /// Composants de `N` (5 attendus) déséchappés.
    pub fn structured_name(&self) -> Option<Vec<String>> {
        self.raw("N").first().map(|value| split_components(value))
    }

    /// Composants de `ADR` (7 attendus) déséchappés.
    pub fn address_components(&self) -> Option<Vec<String>> {
        self.raw("ADR").first().map(|value| split_components(value))
    }

    fn raw(&self, name: &str) -> &[String] {
        self.properties.get(name).map_or(&[], Vec::as_slice)
    }
}

/// Relit un fichier `.vcf` de façon tolérante : dépliage des lignes, groupes `itemN.`
/// retirés, champs propriétaires `X-…` et photos embarquées ignorés, lignes invalides
/// sautées.
pub fn parse_vcards(input: &str) -> Vec<ParsedVCard> {
    let unfolded = unfold_lines(input);
    let mut cards = Vec::new();
    let mut current: Option<ParsedVCard> = None;
    for line in unfolded {
        // Seules les lignes réellement vides sont ignorées : une ligne repliée ne contenant
        // que des espaces fait partie de la valeur et a déjà été dépliée dans la précédente.
        if line.is_empty() {
            continue;
        }
        if line.trim().eq_ignore_ascii_case("BEGIN:VCARD") {
            current = Some(ParsedVCard::default());
            continue;
        }
        if line.trim().eq_ignore_ascii_case("END:VCARD") {
            if let Some(card) = current.take() {
                cards.push(card);
            }
            continue;
        }
        let Some(card) = current.as_mut() else {
            continue;
        };
        // Une ligne de propriété ne doit pas être rognée : les espaces font partie de la
        // valeur (`NOTE:… ` par exemple).
        let Some((head, raw_value)) = line.split_once(':') else {
            continue;
        };
        let name = head.split(';').next().unwrap_or("").to_ascii_uppercase();
        // Groupe `itemN.PROP` : on garde la propriété sous-jacente.
        let name = name.rsplit('.').next().unwrap_or("").to_owned();
        if name.is_empty() || name.starts_with("X-") {
            continue;
        }
        // Photo inline (base64) ignorée ; une URL de photo est conservée.
        if name == "PHOTO" && !is_http_url(raw_value) {
            continue;
        }
        // Valeur conservée telle quelle (échappée) : `first`/`all` la déséchappent.
        card.properties
            .entry(name)
            .or_default()
            .push(raw_value.to_owned());
    }
    cards
}

/// Découpe une valeur structurée sur les `;` non échappés, puis déséchappe chaque partie.
fn split_components(value: &str) -> Vec<String> {
    let mut components = Vec::new();
    let mut current = String::new();
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        match character {
            '\\' => {
                current.push(character);
                if let Some(next) = characters.next() {
                    current.push(next);
                }
            }
            ';' => {
                components.push(std::mem::take(&mut current));
            }
            other => current.push(other),
        }
    }
    components.push(current);
    components
        .into_iter()
        .map(|component| unescape_text(&component))
        .collect()
}

/// Dépile les lignes (CRLF/LF, continuation par espace ou tabulation).
fn unfold_lines(input: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw in input.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(rest) = line.strip_prefix([' ', '\t'])
            && let Some(previous) = lines.last_mut()
        {
            previous.push_str(rest);
            continue;
        }
        lines.push(line.to_owned());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    const REV: TimestampMillis = TimestampMillis(1_797_985_320_000);

    fn sample_contact() -> VCardContact {
        VCardContact {
            uid: uid_for_telegram_id(123),
            first_name: Some("Claire".to_owned()),
            last_name: Some("Dupont".to_owned()),
            display_name: Some("Claire Dupont".to_owned()),
            phone: Some("+33612345678".to_owned()),
            email: Some("claire.dupont@example.com".to_owned()),
            username: Some("claire".to_owned()),
            telegram_id: Some(123),
            organization: None,
            address: None,
            bio: None,
            common_groups: Vec::new(),
            note: Some("Telegram tg://user?id=123".to_owned()),
            photo_url: None,
            rev: REV,
        }
    }

    #[test]
    fn renders_vcard_4_with_crlf_and_required_fields() {
        let rendered = render_contact(&sample_contact());
        let expected = format!(
            "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:urn:uuid:{}\r\nFN:Claire Dupont\r\nN:Dupont;Claire;;;\r\nTEL;VALUE=uri;TYPE=cell,voice:tel:+33612345678\r\nEMAIL:claire.dupont@example.com\r\nNICKNAME:claire\r\nURL:https://t.me/claire\r\nNOTE:Telegram tg://user?id=123\r\nREV:{}\r\nEND:VCARD\r\n",
            uid_for_telegram_id(123),
            REV.to_utc_basic()
        );
        assert_eq!(rendered, expected);
        assert!(!rendered.starts_with('\u{feff}'), "pas de BOM");
        assert!(
            !rendered.replace("\r\n", "").contains('\n'),
            "CRLF uniquement"
        );
        assert!(rendered.ends_with("\r\n"));
    }

    #[test]
    fn escapes_text_values_and_roundtrips() {
        let raw = "a,b;c\\d\ne";
        let escaped = escape_text(raw);
        assert_eq!(escaped, "a\\,b\\;c\\\\d\\ne");
        assert_eq!(unescape_text(&escaped), raw);
        let escaped_contact = VCardContact {
            display_name: Some("Dupont, Claire; test\\x".to_owned()),
            note: Some("ligne1\nligne2".to_owned()),
            ..sample_contact()
        };
        let rendered = render_contact(&escaped_contact);
        assert!(rendered.contains("FN:Dupont\\, Claire\\; test\\\\x\r\n"));
        assert!(rendered.contains("NOTE:ligne1\\nligne2\r\n"));
        let parsed = parse_vcards(&rendered);
        assert_eq!(
            parsed[0].first("FN").as_deref(),
            Some("Dupont, Claire; test\\x")
        );
        assert_eq!(parsed[0].first("NOTE").as_deref(), Some("ligne1\nligne2"));
    }

    #[test]
    fn folds_lines_over_75_octets_without_splitting_utf8() {
        let long = format!("NOTE:{}", "é😀a".repeat(40));
        let folded = fold_line(&long);
        assert!(folded.contains("\r\n "));
        for line in folded.split("\r\n") {
            assert!(line.len() <= FOLD_OCTETS, "ligne de {} octets", line.len());
        }
        // Le dépliage (CRLF + espace retirés) redonne exactement la ligne d'origine.
        let unfolded = folded.replace("\r\n ", "");
        assert_eq!(unfolded, long);
        assert!(std::str::from_utf8(folded.as_bytes()).is_ok());

        let short = "FN:Claire Dupont";
        assert_eq!(fold_line(short), short);
    }

    #[test]
    fn folds_long_notes_inside_rendered_card() {
        let note = "ligne très longue - ".repeat(20).trim_end().to_owned();
        let contact = VCardContact {
            note: Some(note.clone()),
            ..sample_contact()
        };
        let rendered = render_contact(&contact);
        for line in rendered.split("\r\n") {
            assert!(line.len() <= FOLD_OCTETS, "ligne de {} octets", line.len());
        }
        let parsed = parse_vcards(&rendered);
        assert_eq!(parsed[0].first("NOTE").as_deref(), Some(note.as_str()));
    }

    #[test]
    fn renders_nickname_bio_and_categories() {
        let mut contact = sample_contact();
        contact.bio = Some("Bio ligne 1\nligne 2, ok; fin".to_owned());
        contact.common_groups = vec![
            "Groupe B".to_owned(),
            "Groupe A".to_owned(),
            "Groupe A".to_owned(),
            "  ".to_owned(),
        ];
        let rendered = render_contact(&contact);
        assert!(rendered.contains("NICKNAME:claire\r\n"));
        assert!(rendered.contains("CATEGORIES:Groupe A,Groupe B\r\n"));
        assert!(
            rendered.contains(
                "NOTE:Bio ligne 1\\nligne 2\\, ok\\; fin\\nTelegram tg://user?id=123\r\n"
            )
        );

        let card = &parse_vcards(&rendered)[0];
        assert_eq!(card.first("NICKNAME").as_deref(), Some("claire"));
        assert_eq!(
            card.first("CATEGORIES").as_deref(),
            Some("Groupe A,Groupe B")
        );
        assert_eq!(
            card.first("NOTE").as_deref(),
            Some("Bio ligne 1\nligne 2, ok; fin\nTelegram tg://user?id=123")
        );
    }

    #[test]
    fn omits_nickname_and_categories_when_absent() {
        let mut contact = sample_contact();
        contact.username = None;
        contact.common_groups = vec!["   ".to_owned(), String::new()];
        let rendered = render_contact(&contact);
        assert!(!rendered.contains("NICKNAME"));
        assert!(!rendered.contains("CATEGORIES"));
        assert!(!rendered.contains("URL:"));
        // Username invalide (caractères hors [A-Za-z0-9_]) : ni NICKNAME ni URL.
        let mut contact = sample_contact();
        contact.username = Some("nom invalide!".to_owned());
        let rendered = render_contact(&contact);
        assert!(!rendered.contains("NICKNAME"));
        assert!(!rendered.contains("URL:"));
    }

    #[test]
    fn truncates_long_bio_to_500_characters() {
        let long_bio = "é".repeat(BIO_MAX_CHARS + 20);
        let mut contact = sample_contact();
        contact.bio = Some(long_bio.clone());
        let rendered = render_contact(&contact);
        let card = &parse_vcards(&rendered)[0];
        let note = card.first("NOTE").unwrap();
        let bio_part = note.split('\n').next().unwrap();
        assert_eq!(bio_part.chars().count(), BIO_MAX_CHARS + 1);
        assert!(bio_part.ends_with('…'));
        assert_eq!(
            normalize_bio(&long_bio),
            format!("{}…", "é".repeat(BIO_MAX_CHARS))
        );
        assert_eq!(normalize_bio("  courte  "), "courte");
    }

    #[test]
    fn renders_postal_address_on_seven_components() {
        let mut contact = sample_contact();
        contact.address = Some(PostalAddress {
            po_box: None,
            extended: None,
            street: Some("12 rue de l'Église; bât. B".to_owned()),
            locality: Some("Rennes".to_owned()),
            region: Some("Bretagne".to_owned()),
            postal_code: Some("35000".to_owned()),
            country: Some("France".to_owned()),
            kind: None,
        });
        let rendered = render_contact(&contact);
        assert!(rendered.contains(
            "ADR;TYPE=work:;;12 rue de l'Église\\; bât. B;Rennes;Bretagne;35000;France\r\n"
        ));
        let card = &parse_vcards(&rendered)[0];
        let components = card.address_components().unwrap();
        assert_eq!(components.len(), 7);
        assert_eq!(components[0], "");
        assert_eq!(components[1], "");
        assert_eq!(components[2], "12 rue de l'Église; bât. B");
        assert_eq!(components[3], "Rennes");
        assert_eq!(components[4], "Bretagne");
        assert_eq!(components[5], "35000");
        assert_eq!(components[6], "France");

        contact.address = Some(PostalAddress {
            kind: Some("home".to_owned()),
            ..PostalAddress::default()
        });
        assert!(render_contact(&contact).contains("ADR;TYPE=home:;;;;;;\r\n"));
    }

    #[test]
    fn golden_file_matches_renderer() {
        // Golden de référence versionné : accents, emoji, caractères échappés, nom vide,
        // note longue repliée et contact sans téléphone.
        let contacts = vec![
            sample_contact(),
            VCardContact {
                uid: uid_for_telegram_id(456),
                first_name: None,
                last_name: None,
                display_name: Some("Élodie 😀 Dupont, « test »".to_owned()),
                phone: None,
                email: None,
                username: Some("elodie_test".to_owned()),
                telegram_id: Some(456),
                organization: Some("ACME; Studio".to_owned()),
                address: Some(PostalAddress {
                    po_box: None,
                    extended: None,
                    street: Some("1 place du Marché".to_owned()),
                    locality: Some("Lorient".to_owned()),
                    region: None,
                    postal_code: Some("56100".to_owned()),
                    country: Some("France".to_owned()),
                    kind: Some("home".to_owned()),
                }),
                bio: Some(
                    "Bio d'exemple : ligne 1, avec virgule\nligne 2 ; point-virgule et accent é 😀"
                        .to_owned(),
                ),
                common_groups: vec![
                    "Groupe B".to_owned(),
                    "Groupe A".to_owned(),
                    "Groupe A".to_owned(),
                ],
                note: Some(
                    "Note longue pour vérifier le repli des lignes au-delà de soixante-quinze octets sans couper les accents ni les emoji 😀."
                        .to_owned(),
                ),
                photo_url: Some("https://example.org/photo.jpg".to_owned()),
                rev: REV,
            },
        ];
        let rendered = render_file(&contacts);
        let golden = include_str!("../../tests/golden/contacts.vcf");
        assert_eq!(rendered, golden);
        assert_eq!(render_file_bytes(&contacts), golden.as_bytes());
        // Le fichier golden se relit lui aussi sans perte sur les champs émis.
        let cards = parse_vcards(golden);
        assert_eq!(cards.len(), 2);
        assert_eq!(
            cards[1].first("FN").as_deref(),
            Some("Élodie 😀 Dupont, « test »")
        );
    }

    #[test]
    fn normalizes_phones_to_e164() {
        assert_eq!(
            normalize_phone("+33 6 12 34 56 78"),
            Some("+33612345678".to_owned())
        );
        assert_eq!(
            normalize_phone("0033612345678"),
            Some("+33612345678".to_owned())
        );
        // Telegram renvoie le plus souvent l'indicatif sans `+`.
        assert_eq!(
            normalize_phone("33612345678"),
            Some("+33612345678".to_owned())
        );
        assert_eq!(
            normalize_phone("(33) 6-12.34.56.78"),
            Some("+33612345678".to_owned())
        );
        assert_eq!(normalize_phone("0612345678"), None);
        assert_eq!(normalize_phone("12345"), None);
        assert_eq!(normalize_phone("1234567890123456"), None);
        assert_eq!(normalize_phone("abc"), None);
        assert_eq!(normalize_phone(""), None);
    }

    #[test]
    fn uid_is_stable_and_unique_per_user() {
        let first = uid_for_telegram_id(42);
        assert_eq!(first, uid_for_telegram_id(42));
        assert_ne!(first, uid_for_telegram_id(43));
        assert!(uuid::Uuid::parse_str(&first).is_ok());
        assert_eq!(uuid::Uuid::parse_str(&first).unwrap().get_version_num(), 8);
        // Format lisible attendu : minuscules, tirets, 36 caractères.
        assert_eq!(first.len(), 36);
        assert_eq!(
            first.chars().filter(|character| *character == '-').count(),
            4
        );
    }

    #[test]
    fn maps_telegram_contacts_and_skips_operator_and_duplicates() {
        let contacts = vec![
            TelegramContact {
                user_id: TelegramUserId(42),
                first_name: Some("Moi".to_owned()),
                ..TelegramContact::new(TelegramUserId(42))
            },
            TelegramContact {
                user_id: TelegramUserId(1),
                first_name: Some("Claire".to_owned()),
                last_name: Some("Dupont".to_owned()),
                username: Some("@claire".to_owned()),
                phone: Some("33612345678".to_owned()),
            },
            // Doublon de téléphone : ignoré.
            TelegramContact {
                user_id: TelegramUserId(2),
                first_name: Some("Claire bis".to_owned()),
                phone: Some("+33 6 12 34 56 78".to_owned()),
                ..TelegramContact::new(TelegramUserId(2))
            },
            // Profil vide : contact conservé avec repli `#id`.
            TelegramContact::new(TelegramUserId(3)),
        ];
        let selection = contacts_from_telegram(&contacts, Some(TelegramUserId(42)), REV);
        assert_eq!(selection.skipped, 2);
        assert_eq!(selection.contacts.len(), 2);
        assert_eq!(selection.contacts[0].telegram_id, Some(1));
        assert_eq!(selection.contacts[1].telegram_id, Some(3));

        let claire = &selection.contacts[0];
        assert_eq!(claire.uid, uid_for_telegram_id(1));
        assert_eq!(claire.display_name.as_deref(), Some("Claire Dupont"));
        assert_eq!(claire.phone.as_deref(), Some("+33612345678"));
        assert_eq!(claire.username.as_deref(), Some("claire"));

        let anonymous = &selection.contacts[1];
        assert_eq!(formatted_name(anonymous), "#3");
        assert_eq!(structured_name(anonymous), ";;;;");

        let rendered = render_file(&selection.contacts);
        assert_eq!(rendered.matches("BEGIN:VCARD").count(), 2);
        assert_eq!(rendered.matches("VERSION:4.0").count(), 2);
        assert!(rendered.contains("TEL;VALUE=uri;TYPE=cell,voice:tel:+33612345678\r\n"));
        assert!(rendered.contains("URL:https://t.me/claire\r\n"));
        assert!(rendered.contains("FN:#3\r\n"));
    }

    #[test]
    fn maps_profiles_with_name_split_and_fallback() {
        let entries = vec![
            (
                TelegramUserId(10),
                Profile {
                    display_name: Some("Claire Dupont".to_owned()),
                    username: None,
                },
            ),
            (
                TelegramUserId(11),
                Profile {
                    display_name: Some("Madonna".to_owned()),
                    username: Some("madonna".to_owned()),
                },
            ),
            (
                TelegramUserId(12),
                Profile {
                    display_name: None,
                    username: Some("sans_nom".to_owned()),
                },
            ),
            (TelegramUserId(13), Profile::default()),
        ];
        let selection = contacts_from_profiles(&entries, None, REV);
        assert_eq!(selection.skipped, 0);
        assert_eq!(selection.contacts.len(), 4);

        assert_eq!(selection.contacts[0].first_name.as_deref(), Some("Claire"));
        assert_eq!(selection.contacts[0].last_name.as_deref(), Some("Dupont"));
        assert_eq!(structured_name(&selection.contacts[0]), "Dupont;Claire;;;");

        assert_eq!(selection.contacts[1].first_name, None);
        assert_eq!(selection.contacts[1].last_name.as_deref(), Some("Madonna"));
        assert_eq!(structured_name(&selection.contacts[1]), "Madonna;;;;");

        assert_eq!(formatted_name(&selection.contacts[2]), "@sans_nom");
        assert_eq!(formatted_name(&selection.contacts[3]), "#13");
        assert_eq!(selection.contacts[3].first_name, None);
        assert_eq!(selection.contacts[3].last_name, None);
    }

    #[test]
    fn parse_roundtrip_reads_back_generated_file() {
        let file = render_file(&[sample_contact()]);
        let cards = parse_vcards(&file);
        assert_eq!(cards.len(), 1);
        let card = &cards[0];
        assert_eq!(card.version().as_deref(), Some("4.0"));
        assert_eq!(card.first("FN").as_deref(), Some("Claire Dupont"));
        assert_eq!(
            card.structured_name(),
            Some(vec![
                "Dupont".to_owned(),
                "Claire".to_owned(),
                String::new(),
                String::new(),
                String::new()
            ])
        );
        assert_eq!(card.first("TEL").as_deref(), Some("tel:+33612345678"));
        assert_eq!(
            card.first("EMAIL").as_deref(),
            Some("claire.dupont@example.com")
        );
        assert_eq!(card.first("URL").as_deref(), Some("https://t.me/claire"));
        assert_eq!(
            card.first("NOTE").as_deref(),
            Some("Telegram tg://user?id=123")
        );
        assert_eq!(
            card.first("UID"),
            Some(format!("urn:uuid:{}", uid_for_telegram_id(123)))
        );
        assert_eq!(card.first("REV"), Some(REV.to_utc_basic()));
    }

    #[test]
    fn tolerant_import_ignores_owner_fields_and_inline_photos() {
        let external = [
            "BEGIN:VCARD\r\n",
            "VERSION:3.0\r\n",
            "FN:Externe\r\n",
            "TEL;TYPE=CELL:+33600000000\r\n",
            "item1.TEL:+33611111111\r\n",
            "item1.X-ABLabel:Maison\r\n",
            "X-CUSTOM:secret\r\n",
            "PHOTO;ENCODING=b;TYPE=JPEG:QUJDREVG\r\n",
            "PHOTO;VALUE=uri:https://example.org/p.jpg\r\n",
            "NOTE:ligne repliée très longue qui continue \r\n",
            " sur la ligne suivante\r\n",
            "END:VCARD\r\n",
        ]
        .concat();
        let cards = parse_vcards(&external);
        assert_eq!(cards.len(), 1);
        let card = &cards[0];
        assert_eq!(card.version().as_deref(), Some("3.0"));
        assert_eq!(card.first("FN").as_deref(), Some("Externe"));
        assert_eq!(
            card.all("TEL"),
            vec!["+33600000000".to_owned(), "+33611111111".to_owned()]
        );
        assert!(!card.contains("X-CUSTOM"));
        assert!(!card.contains("X-ABLABEL"));
        // Photo base64 ignorée, photo URL conservée.
        assert_eq!(
            card.all("PHOTO"),
            vec!["https://example.org/p.jpg".to_owned()]
        );
        assert_eq!(
            card.first("NOTE").as_deref(),
            Some("ligne repliée très longue qui continue sur la ligne suivante")
        );
        assert!(parse_vcards("pas une vcard").is_empty());
    }

    #[test]
    fn photo_is_emitted_only_as_uri() {
        let mut contact = sample_contact();
        contact.photo_url = Some("https://example.org/photo.jpg".to_owned());
        assert!(
            render_contact(&contact).contains("PHOTO;VALUE=uri:https://example.org/photo.jpg\r\n")
        );
        contact.photo_url = Some("data:image/jpeg;base64,AAAA".to_owned());
        assert!(!render_contact(&contact).contains("PHOTO"));
    }
}
