use sqlx::SqlitePool;
use sqlx::migrate::Migrator;

use crate::error::CoreError;

/// Migrations embarquées à la compilation depuis `migrations/` à la racine du dépôt.
pub static MIGRATOR: Migrator = sqlx::migrate!("../../migrations");

/// Applique les migrations en attente.
///
/// La baseline est idempotente : sur une base créée par `prisma db push`, elle ne
/// recrée pas les tables existantes et enregistre simplement la migration comme
/// appliquée dans `_sqlx_migrations`.
pub async fn run(pool: &SqlitePool) -> Result<(), CoreError> {
    MIGRATOR
        .run(pool)
        .await
        .map_err(|error| CoreError::Migration(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::pool;

    #[tokio::test]
    async fn applies_baseline_to_fresh_database() {
        let path =
            std::env::temp_dir().join(format!("userbot-migrate-{}.db", uuid::Uuid::new_v4()));
        let pool = pool::connect(&path).await.unwrap();
        run(&pool).await.unwrap();
        let tables: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        for expected in [
            "campaign_runs",
            "deliveries",
            "execution_tasks",
            "subscriptions",
            "triggers",
            "users",
            "workflow_steps",
            "workflows",
        ] {
            assert!(
                tables.iter().any(|table| table == expected),
                "table {expected}"
            );
        }
        assert!(tables.iter().any(|table| table == "_sqlx_migrations"));

        // Une seconde exécution ne réapplique rien et ne casse pas les données.
        run(&pool).await.unwrap();
        let versions: i64 = sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(versions, 1);
        pool.close().await;
        let _ = std::fs::remove_file(&path);
    }
}
