use anyhow::Context;
use sqlx::{FromRow, PgPool};

use crate::{
    dto::{
        article::ArticleListItem,
        bookmark::{
            BookmarkFolderResponse, BookmarkItem, BookmarkListResponse, BookmarkResponse,
            BookmarkedPlaceItem, CreateBookmarkRequest, CreateFolderRequest, UpdateFolderRequest,
        },
    },
    error::{AppError, AppResult},
};

const MAX_PAGE_SIZE: i64 = 100;

/// Which bookmarks `b` of user $1 a list shows, for type $2 and folder $3. `r` is the redirect of
/// its place. Of bookmarks on places that were merged, only the newest is listed.
const LISTED: &str = r#"
    b.user_id = $1
    AND ($2::text IS NULL OR b.bookmark_type = $2)
    AND ($3::bigint IS NULL OR b.folder_id = $3)
    AND NOT EXISTS (
        SELECT 1 FROM tb_bookmark o
        LEFT JOIN tb_place_redirect ro ON ro.old_place_id = o.place_id
        WHERE o.user_id = $1
          AND ($3::bigint IS NULL OR o.folder_id = $3)
          AND o.place_id <> b.place_id
          AND COALESCE(ro.new_place_id, o.place_id) = COALESCE(r.new_place_id, b.place_id)
          AND (o.created_at, o.id) > (b.created_at, b.id)
    )
"#;

#[derive(Debug, FromRow)]
struct FolderRow {
    id: i64,
    name: String,
}

#[derive(Debug, FromRow)]
struct BookmarkRow {
    id: i64,
    bookmark_type: String,
    article_id: Option<i64>,
    place_id: Option<i32>,
    folder_id: Option<i64>,
}

#[derive(Debug, FromRow)]
struct BookmarkWithDetailRow {
    id: i64,
    bookmark_type: String,
    article_id: Option<i64>,
    place_id: Option<i32>,
    folder_id: Option<i64>,
    created_at: chrono::DateTime<chrono::Utc>,
    // article fields (NULL when bookmark_type = 'PLACE')
    article_thumbnail: Option<String>,
    article_title: Option<String>,
    article_summary: Option<String>,
    article_quality: Option<f32>,
    article_keywords: Option<Vec<String>>,
    // place fields (NULL when bookmark_type = 'ARTICLE')
    place_name: Option<String>,
    place_google_name: Option<String>,
    place_category: Option<String>,
    place_lat: Option<f64>,
    place_lng: Option<f64>,
    place_rating: Option<f32>,
    place_formatted_address: Option<String>,
}

pub async fn get_folders(db: &PgPool, user_id: i64) -> AppResult<Vec<BookmarkFolderResponse>> {
    let rows = sqlx::query_as::<_, FolderRow>(
        "SELECT id, name FROM tb_bookmark_folder WHERE user_id = $1 ORDER BY created_at ASC",
    )
    .bind(user_id)
    .fetch_all(db)
    .await
    .context("폴더 목록 조회 중 오류가 발생했습니다.")?;

    Ok(rows
        .into_iter()
        .map(|r| BookmarkFolderResponse {
            id: r.id,
            name: r.name,
        })
        .collect())
}

pub async fn create_folder(
    db: &PgPool,
    user_id: i64,
    req: CreateFolderRequest,
) -> AppResult<BookmarkFolderResponse> {
    let row = sqlx::query_as::<_, FolderRow>(
        "INSERT INTO tb_bookmark_folder (user_id, name) VALUES ($1, $2) RETURNING id, name",
    )
    .bind(user_id)
    .bind(&req.name)
    .fetch_one(db)
    .await
    .context("폴더 생성 중 오류가 발생했습니다.")?;

    Ok(BookmarkFolderResponse {
        id: row.id,
        name: row.name,
    })
}

pub async fn update_folder(
    db: &PgPool,
    user_id: i64,
    folder_id: i64,
    req: UpdateFolderRequest,
) -> AppResult<BookmarkFolderResponse> {
    let row = sqlx::query_as::<_, FolderRow>(
        r#"
        UPDATE tb_bookmark_folder
        SET name = $1
        WHERE id = $2 AND user_id = $3
        RETURNING id, name
        "#,
    )
    .bind(&req.name)
    .bind(folder_id)
    .bind(user_id)
    .fetch_optional(db)
    .await
    .context("폴더 수정 중 오류가 발생했습니다.")?
    .ok_or_else(|| AppError::NotFound("폴더를 찾을 수 없거나 접근 권한이 없습니다.".to_string()))?;

    Ok(BookmarkFolderResponse {
        id: row.id,
        name: row.name,
    })
}

pub async fn delete_folder(db: &PgPool, user_id: i64, folder_id: i64) -> AppResult<()> {
    let affected = sqlx::query("DELETE FROM tb_bookmark_folder WHERE id = $1 AND user_id = $2")
        .bind(folder_id)
        .bind(user_id)
        .execute(db)
        .await
        .context("폴더 삭제 중 오류가 발생했습니다.")?
        .rows_affected();

    if affected == 0 {
        return Err(AppError::NotFound(
            "폴더를 찾을 수 없거나 접근 권한이 없습니다.".to_string(),
        ));
    }

    Ok(())
}

pub async fn list_bookmarks(
    db: &PgPool,
    user_id: i64,
    bookmark_type: Option<&str>,
    folder_id: Option<i64>,
    page: i64,
    page_size: i64,
) -> AppResult<BookmarkListResponse> {
    let page_size = page_size.clamp(1, MAX_PAGE_SIZE);
    let offset = page.max(0) * page_size;

    let rows = sqlx::query_as::<_, BookmarkWithDetailRow>(&format!(
        r#"
        SELECT
            b.id,
            b.bookmark_type,
            b.article_id,
            p.id                 AS place_id,
            b.folder_id,
            b.created_at,
            a.thumbnail          AS article_thumbnail,
            a.title              AS article_title,
            a.summary            AS article_summary,
            a.quality            AS article_quality,
            a.keywords           AS article_keywords,
            p.name               AS place_name,
            p.google_name        AS place_google_name,
            p.category           AS place_category,
            ST_Y(p.geom)         AS place_lat,
            ST_X(p.geom)         AS place_lng,
            p.rating             AS place_rating,
            p.formatted_address  AS place_formatted_address
        FROM tb_bookmark b
        LEFT JOIN tb_article_metadata a ON a.id = b.article_id
        LEFT JOIN tb_place_redirect r ON r.old_place_id = b.place_id
        LEFT JOIN tb_place p ON p.id = COALESCE(r.new_place_id, b.place_id)
        WHERE {LISTED}
        ORDER BY b.created_at DESC
        LIMIT $4 OFFSET $5
        "#,
    ))
    .bind(user_id)
    .bind(bookmark_type)
    .bind(folder_id)
    .bind(page_size)
    .bind(offset)
    .fetch_all(db)
    .await
    .context("북마크 목록 조회 중 오류가 발생했습니다.")?;

    let total: i64 = sqlx::query_scalar(&format!(
        r#"
        SELECT COUNT(*)
        FROM tb_bookmark b
        LEFT JOIN tb_place_redirect r ON r.old_place_id = b.place_id
        WHERE {LISTED}
        "#,
    ))
    .bind(user_id)
    .bind(bookmark_type)
    .bind(folder_id)
    .fetch_one(db)
    .await
    .context("북마크 총 개수 조회 중 오류가 발생했습니다.")?;

    let bookmarks: Vec<BookmarkItem> = rows
        .into_iter()
        .map(|r| {
            let target_id = r
                .article_id
                .unwrap_or_else(|| r.place_id.unwrap_or(0) as i64);

            let article = r.article_title.map(|title| ArticleListItem {
                id: r.article_id.unwrap_or(0),
                thumbnail: r.article_thumbnail,
                title,
                summary: r.article_summary.unwrap_or_default(),
                quality: r.article_quality.unwrap_or(0.0),
                keywords: r.article_keywords.unwrap_or_default(),
                is_bookmarked: true,
            });

            let place = r.place_name.map(|name| BookmarkedPlaceItem {
                id: r.place_id.unwrap_or(0),
                name,
                google_name: r.place_google_name,
                category: r.place_category.unwrap_or_default(),
                lat: r.place_lat.unwrap_or(0.0),
                lng: r.place_lng.unwrap_or(0.0),
                rating: r.place_rating,
                formatted_address: r.place_formatted_address,
            });

            BookmarkItem {
                id: r.id,
                bookmark_type: r.bookmark_type,
                target_id,
                folder_id: r.folder_id,
                saved_at: r.created_at,
                article,
                place,
            }
        })
        .collect();

    let has_more = offset + (bookmarks.len() as i64) < total;
    Ok(BookmarkListResponse {
        bookmarks,
        has_more,
        total,
    })
}

pub async fn delete_bookmark(db: &PgPool, user_id: i64, bookmark_id: i64) -> AppResult<()> {
    // The list shows one bookmark for merged places: the ones it hides in that folder go with it,
    // or the place would seem to come back.
    let affected = sqlx::query(
        r#"
        DELETE FROM tb_bookmark b
        USING tb_bookmark t
        LEFT JOIN tb_place_redirect rt ON rt.old_place_id = t.place_id
        WHERE t.id = $1 AND t.user_id = $2 AND b.user_id = $2
          AND (b.id = t.id OR (
              b.place_id <> t.place_id
              AND b.folder_id IS NOT DISTINCT FROM t.folder_id
              AND COALESCE(rt.new_place_id, t.place_id) = COALESCE(
                  (SELECT new_place_id FROM tb_place_redirect WHERE old_place_id = b.place_id),
                  b.place_id
              )
          ))
        "#,
    )
    .bind(bookmark_id)
    .bind(user_id)
    .execute(db)
    .await
    .context("북마크 삭제 중 오류가 발생했습니다.")?
    .rows_affected();

    if affected == 0 {
        return Err(AppError::NotFound(
            "북마크를 찾을 수 없거나 접근 권한이 없습니다.".to_string(),
        ));
    }

    Ok(())
}

pub async fn create_bookmark(
    db: &PgPool,
    user_id: i64,
    req: CreateBookmarkRequest,
) -> AppResult<BookmarkResponse> {
    let btype = req.bookmark_type.to_uppercase();
    if btype != "ARTICLE" && btype != "PLACE" {
        return Err(AppError::Validation(
            "bookmark_type은 ARTICLE 또는 PLACE여야 합니다.".to_string(),
        ));
    }

    // Validate folder ownership if provided
    if let Some(fid) = req.folder_id {
        let folder_exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM tb_bookmark_folder WHERE id = $1 AND user_id = $2)",
        )
        .bind(fid)
        .bind(user_id)
        .fetch_one(db)
        .await
        .context("폴더 확인 중 오류")?;

        if !folder_exists {
            return Err(AppError::NotFound(
                "폴더를 찾을 수 없거나 접근 권한이 없습니다.".to_string(),
            ));
        }
    }

    let (article_id, place_id): (Option<i64>, Option<i32>) = match btype.as_str() {
        "ARTICLE" => (Some(req.target_id), None),
        "PLACE" => (None, Some(req.target_id as i32)),
        _ => unreachable!(),
    };

    let row = sqlx::query_as::<_, BookmarkRow>(
        r#"
        INSERT INTO tb_bookmark (user_id, folder_id, bookmark_type, article_id, place_id)
        VALUES ($1, $2, $3, $4, $5)
        RETURNING id, bookmark_type, article_id, place_id, folder_id
        "#,
    )
    .bind(user_id)
    .bind(req.folder_id)
    .bind(&btype)
    .bind(article_id)
    .bind(place_id)
    .fetch_one(db)
    .await
    .context("북마크 생성 중 오류가 발생했습니다.")?;

    Ok(BookmarkResponse {
        id: row.id,
        bookmark_type: row.bookmark_type,
        article_id: row.article_id,
        place_id: row.place_id,
        folder_id: row.folder_id,
    })
}
