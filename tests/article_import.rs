//! Migration 015: one article per link, and what a batch of added posts needs.

use sqlx::{migrate::Migrator, PgPool};

const ARTICLE_IMPORT: i64 = 15;

static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn run(db: &PgPool, sql: &str) -> Result<u64, sqlx::Error> {
    let done = sqlx::query(sql).execute(db).await?;
    Ok(done.rows_affected())
}

/// All migrations before 015.
async fn migrate_to_014(db: &PgPool) {
    let earlier = MIGRATOR.iter().filter(|m| m.version < ARTICLE_IMPORT);
    let migrator = Migrator {
        migrations: earlier.cloned().collect(),
        ignore_missing: false,
        locking: true,
    };
    migrator.run(db).await.unwrap();
}

async fn links(db: &PgPool) -> Vec<(i64, String, bool)> {
    sqlx::query_as("SELECT id, link, is_duplicate FROM tb_article_metadata ORDER BY id")
        .fetch_all(db)
        .await
        .unwrap()
}

/// The service has links that are stored twice: they must neither stop the migration nor go away.
#[sqlx::test(migrations = false)]
async fn stored_duplicates_stay_and_new_ones_are_refused(db: PgPool) {
    migrate_to_014(&db).await;
    let seed = "INSERT INTO tb_article_metadata (id, title, link) VALUES
        (1, 'a', 'https://example.com/a'), (2, 'b', 'https://example.com/b'),
        (3, 'a again', 'https://example.com/a'), (4, 'a again', 'https://example.com/a')";
    run(&db, seed).await.unwrap();

    MIGRATOR.run(&db).await.unwrap();

    let row = |id, name: &str, twice| (id, format!("https://example.com/{name}"), twice);
    let stored = [
        row(1, "a", false),
        row(2, "b", false),
        row(3, "a", true),
        row(4, "a", true),
    ];
    assert_eq!(links(&db).await, stored);
    let add = "INSERT INTO tb_article_metadata (id, title, link) VALUES";
    for link in ["a", "b"] {
        let again = format!("{add} (10, 'new', 'https://example.com/{link}')");
        assert!(run(&db, &again).await.is_err(), "{link} was added again");
    }
    let new = format!("{add} (11, 'new', 'https://example.com/c')");
    assert_eq!(run(&db, &new).await.unwrap(), 1);

    // A manual rollback deletes the row in `_sqlx_migrations`; upgrading again must not fail.
    let forget = format!("DELETE FROM _sqlx_migrations WHERE version = {ARTICLE_IMPORT}");
    run(&db, &forget).await.unwrap();
    MIGRATOR.run(&db).await.unwrap();
    assert_eq!(links(&db).await[..4], stored);
}

#[sqlx::test(migrations = "./migrations")]
async fn visits_and_the_history_take_known_values_only(db: PgPool) {
    let visit = |id: i32, visit: &str| {
        format!(
            "INSERT INTO tb_article_metadata (title, link, visit_type)
             VALUES ('t', 'https://example.com/{id}', {visit})"
        )
    };
    for (id, known) in ["NULL", "'first'", "'repeat'"].into_iter().enumerate() {
        run(&db, &visit(id as i32, known)).await.unwrap();
    }
    assert!(run(&db, &visit(9, "'often'")).await.is_err());

    let log = |kind: &str| {
        format!(
            "INSERT INTO tb_article_change_log (kind, article_id, batch_id, decided_by)
             VALUES ('{kind}', 1, 'b1', 'test')"
        )
    };
    run(&db, &log("import")).await.unwrap();
    run(&db, &log("undo")).await.unwrap();
    assert!(run(&db, &log("import")).await.is_err(), "logged twice");
    assert!(run(&db, &log("delete")).await.is_err());
}
