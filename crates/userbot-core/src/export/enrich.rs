//! Enrichissement réseau des contacts : bio (`UserFull.about`) et groupes en commun.

use std::collections::BTreeSet;
use std::future::Future;
use std::time::Duration;

use crate::domain::{TelegramError, TelegramUserId};
use crate::export::vcard::{VCardContact, normalize_bio};
use crate::telegram::TelegramGateway;

/// Nombre maximal de groupes en commun repris par contact (défaut de l'export).
pub const DEFAULT_MAX_GROUPS: usize = 3;

/// Options d'enrichissement (un appel réseau par contact et par champ activé).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnrichmentOptions {
    pub with_bio: bool,
    pub with_common_groups: bool,
    pub max_groups: usize,
}

impl Default for EnrichmentOptions {
    /// Enrichissement activé par défaut : bio et groupes en commun, 3 groupes au plus.
    fn default() -> Self {
        Self {
            with_bio: true,
            with_common_groups: true,
            max_groups: DEFAULT_MAX_GROUPS,
        }
    }
}

impl EnrichmentOptions {
    /// Aucun appel réseau d'enrichissement (export minimal).
    pub fn none() -> Self {
        Self {
            with_bio: false,
            with_common_groups: false,
            max_groups: DEFAULT_MAX_GROUPS,
        }
    }
}

/// Compteurs d'un enrichissement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EnrichmentReport {
    pub contacts: usize,
    /// Contacts ayant reçu une bio non vide.
    pub bios: usize,
    /// Contacts ayant reçu au moins un groupe en commun.
    pub group_lists: usize,
    /// Appels en échec (champ ignoré pour ce contact, jamais bloquant).
    pub failures: usize,
}

/// Complète les contacts en place (bio, groupes en commun), sans réseau si tout est
/// désactivé.
///
/// Les appels sont séquentiels pour ménager les limites Telegram. Un échec sur un contact
/// (confidentialité, compte supprimé, erreur réseau) est journalisé puis ignoré ;
/// un `FloodWait` est attendu puis la requête est retentée une fois.
pub async fn enrich_contacts(
    contacts: &mut [VCardContact],
    gateway: &dyn TelegramGateway,
    options: &EnrichmentOptions,
) -> EnrichmentReport {
    let mut report = EnrichmentReport {
        contacts: contacts.len(),
        ..EnrichmentReport::default()
    };
    if !options.with_bio && !options.with_common_groups {
        return report;
    }

    for contact in contacts.iter_mut() {
        let Some(id) = contact.telegram_id else {
            continue;
        };
        let user_id = TelegramUserId(id);

        if options.with_bio {
            match call_with_flood_retry(|| gateway.get_user_full(user_id)).await {
                Ok(Some(bio)) => {
                    let bio = normalize_bio(&bio);
                    if !bio.is_empty() {
                        contact.bio = Some(bio);
                        report.bios += 1;
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    report.failures += 1;
                    tracing::warn!(
                        event = "contacts.bio_skipped",
                        userId = id,
                        code = error.code(),
                        err = %error,
                        "contacts.bio_skipped"
                    );
                }
            }
        }

        if options.with_common_groups {
            match call_with_flood_retry(|| gateway.get_common_chats(user_id, options.max_groups))
                .await
            {
                Ok(groups) => {
                    let groups = normalize_groups(groups, options.max_groups);
                    if !groups.is_empty() {
                        contact.common_groups = groups;
                        report.group_lists += 1;
                    }
                }
                Err(error) => {
                    report.failures += 1;
                    tracing::warn!(
                        event = "contacts.groups_skipped",
                        userId = id,
                        code = error.code(),
                        err = %error,
                        "contacts.groups_skipped"
                    );
                }
            }
        }
    }
    report
}

/// Titres dédoublonnés, triés, sans vides, limités à `max_groups`.
fn normalize_groups(groups: Vec<String>, max_groups: usize) -> Vec<String> {
    if max_groups == 0 {
        return Vec::new();
    }
    let mut unique: BTreeSet<String> = BTreeSet::new();
    for group in groups {
        let title = group.trim();
        if !title.is_empty() {
            unique.insert(title.to_owned());
        }
    }
    unique.into_iter().take(max_groups).collect()
}

async fn call_with_flood_retry<T, F, Fut>(call: F) -> Result<T, TelegramError>
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<T, TelegramError>>,
{
    match call().await {
        Err(TelegramError::FloodWait { seconds }) => {
            tokio::time::sleep(Duration::from_secs(u64::from(seconds.max(1)))).await;
            call().await
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::Profile;
    use crate::export::vcard::contacts_from_profiles;
    use crate::test_support::FakeTelegramGateway;
    use crate::time::TimestampMillis;

    const REV: TimestampMillis = TimestampMillis(1_797_985_320_000);

    fn contacts() -> Vec<VCardContact> {
        let entries = vec![
            (
                TelegramUserId(10),
                Profile {
                    display_name: Some("Claire Dupont".to_owned()),
                    username: Some("claire".to_owned()),
                },
            ),
            (
                TelegramUserId(11),
                Profile {
                    display_name: Some("Bob".to_owned()),
                    username: None,
                },
            ),
        ];
        contacts_from_profiles(&entries, None, REV).contacts
    }

    #[test]
    fn default_options_enrich_with_three_groups() {
        let options = EnrichmentOptions::default();
        assert!(options.with_bio);
        assert!(options.with_common_groups);
        assert_eq!(options.max_groups, 3);
        assert_eq!(DEFAULT_MAX_GROUPS, 3);

        let none = EnrichmentOptions::none();
        assert!(!none.with_bio);
        assert!(!none.with_common_groups);
        assert_eq!(none.max_groups, 3);
    }

    #[tokio::test]
    async fn disabled_options_make_no_changes() {
        let gateway = FakeTelegramGateway::new()
            .with_bio(10, "Bio de Claire")
            .with_common_chats(10, &["Groupe A"]);
        let mut contacts = contacts();
        let report = enrich_contacts(&mut contacts, &gateway, &EnrichmentOptions::none()).await;
        assert_eq!(
            report,
            EnrichmentReport {
                contacts: 2,
                ..EnrichmentReport::default()
            }
        );
        assert!(contacts[0].bio.is_none());
        assert!(contacts[0].common_groups.is_empty());
    }

    #[tokio::test]
    async fn fills_bio_and_sorted_deduped_capped_groups() {
        let gateway = FakeTelegramGateway::new()
            .with_bio(10, "  Bio de Claire\nligne 2  ")
            .with_common_chats(10, &["Groupe B", "Groupe A", "Groupe A", " ", "Groupe C"])
            .with_common_chats(11, &["Groupe A"]);
        let mut contacts = contacts();
        let options = EnrichmentOptions {
            with_bio: true,
            with_common_groups: true,
            max_groups: 2,
        };
        let report = enrich_contacts(&mut contacts, &gateway, &options).await;
        assert_eq!(
            report,
            EnrichmentReport {
                contacts: 2,
                bios: 1,
                group_lists: 2,
                failures: 0,
            }
        );

        assert_eq!(contacts[0].bio.as_deref(), Some("Bio de Claire\nligne 2"));
        // Dédoublonné, trié, plafonné à 2.
        assert_eq!(
            contacts[0].common_groups,
            vec!["Groupe A".to_owned(), "Groupe B".to_owned()]
        );
        assert!(contacts[1].bio.is_none());
        assert_eq!(contacts[1].common_groups, vec!["Groupe A".to_owned()]);
    }

    #[tokio::test]
    async fn blanks_are_ignored_and_errors_do_not_stop_the_export() {
        let gateway = FakeTelegramGateway::new()
            .with_bio(10, "   ")
            .with_bio_error(TelegramError::Unavailable("panne".into()))
            .with_common_chats_error(TelegramError::UserDeactivated);
        let mut contacts = contacts();
        let options = EnrichmentOptions {
            with_bio: true,
            with_common_groups: true,
            max_groups: DEFAULT_MAX_GROUPS,
        };
        let report = enrich_contacts(&mut contacts, &gateway, &options).await;
        // 2 contacts × 2 champs en échec.
        assert_eq!(report.failures, 4);
        assert_eq!(report.bios, 0);
        assert_eq!(report.group_lists, 0);
        assert!(contacts.iter().all(|contact| contact.bio.is_none()));
        assert!(
            contacts
                .iter()
                .all(|contact| contact.common_groups.is_empty())
        );
    }

    #[tokio::test]
    async fn bio_only_keeps_groups_untouched() {
        let gateway = FakeTelegramGateway::new()
            .with_bio(10, "Bio")
            .with_common_chats(10, &["Groupe A"]);
        let mut contacts = contacts();
        let options = EnrichmentOptions {
            with_bio: true,
            with_common_groups: false,
            max_groups: DEFAULT_MAX_GROUPS,
        };
        let report = enrich_contacts(&mut contacts, &gateway, &options).await;
        assert_eq!(report.bios, 1);
        assert_eq!(report.group_lists, 0);
        assert_eq!(contacts[0].bio.as_deref(), Some("Bio"));
        assert!(contacts[0].common_groups.is_empty());
    }

    #[test]
    fn normalizes_group_titles() {
        assert_eq!(normalize_groups(Vec::new(), 10), Vec::<String>::new());
        assert_eq!(
            normalize_groups(vec![" b ".into(), "a".into(), "a".into(), "".into()], 10),
            vec!["a".to_owned(), "b".to_owned()]
        );
        assert_eq!(
            normalize_groups(vec!["b".into(), "a".into()], 0),
            Vec::<String>::new()
        );
    }
}
