#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use userbot_core::db::{connect, repos, run_migrations};
use userbot_core::domain::Entity;

/// Test de compatibilité avec une copie de la base NestJS/Prisma.
///
/// Exécuté uniquement si `TELEGRAM_LEGACY_DB` pointe vers une copie de la base ;
/// sans cette variable (CI), le test est ignoré sans échouer.
#[tokio::test]
async fn adopts_legacy_database_copy() {
    let Some(source) = std::env::var_os("TELEGRAM_LEGACY_DB") else {
        return;
    };
    let source = PathBuf::from(source);
    if !source.is_file() {
        return;
    }
    let copy = std::env::temp_dir().join(format!("userbot-legacy-{}.db", uuid::Uuid::new_v4()));
    std::fs::copy(&source, &copy).unwrap();

    let pool = connect(&copy).await.unwrap();
    run_migrations(&pool).await.unwrap();
    // La baseline est idempotente : une seconde exécution doit être sans effet.
    run_migrations(&pool).await.unwrap();

    let user_columns: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_table_info('users')")
            .fetch_all(&pool)
            .await
            .unwrap();
    for column in [
        "id_telegram",
        "username",
        "display_name",
        "current_reminder_ref",
        "current_poll_ref",
        "last_immediate_send_at",
        "created_at",
        "updated_at",
    ] {
        assert!(
            user_columns.iter().any(|name| name == column),
            "colonne users manquante : {column}"
        );
    }

    let first_user_id: i64 = sqlx::query_scalar("SELECT id_telegram FROM users LIMIT 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    let user = repos::get_user(&pool, first_user_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(user.id_telegram, first_user_id);
    assert!(user.created_at.0 > 1_000_000_000_000);
    assert!(user.updated_at.0 >= user.created_at.0);

    let workflows = repos::list_workflows(&pool).await.unwrap();
    assert!(!workflows.is_empty());
    let mut found_entities = false;
    for workflow in &workflows {
        for step in repos::list_steps_by_workflow(&pool, &workflow.id)
            .await
            .unwrap()
        {
            let payload = step.payload_json().unwrap();
            let Some(entities) = payload.get("entities") else {
                continue;
            };
            let entities: Vec<Entity> = serde_json::from_value(entities.clone()).unwrap();
            assert!(!entities.is_empty());
            for entity in &entities {
                if entity.class_name == "MessageEntityMentionName" {
                    assert!(entity.string_field("userId").is_some());
                }
                let serialized = serde_json::to_value(entity).unwrap();
                assert!(serialized.get("className").is_some());
            }
            found_entities = true;
        }
    }
    assert!(found_entities, "aucun config_payload avec entités trouvé");

    pool.close().await;
    let _ = std::fs::remove_file(&copy);
}
