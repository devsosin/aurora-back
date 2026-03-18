use anyhow::Context;
use sqlx::{FromRow, PgPool};

use crate::{
    dto::bookmark::{
        BookmarkFolderResponse, BookmarkListResponse, BookmarkResponse, CreateBookmarkRequest,
        CreateFolderRequest, UpdateFolderRequest,
    },
    error::{AppError, AppResult},
};

const MAX_PAGE_SIZE: i64 = 100;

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
        .map(|r| BookmarkFolderResponse { id: r.id, name: r.name })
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

    Ok(BookmarkFolderResponse { id: row.id, name: row.name })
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

    Ok(BookmarkFolderResponse { id: row.id, name: row.name })
}

pub async fn delete_folder(db: &PgPool, user_id: i64, folder_id: i64) -> AppResult<()> {
    let affected = sqlx::query(
        "DELETE FROM tb_bookmark_folder WHERE id = $1 AND user_id = $2",
    )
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
    let page_size = page_size.min(MAX_PAGE_SIZE).max(1);
    let offset = page.max(0) * page_size;

    let rows = sqlx::query_as::<_, BookmarkRow>(
        r#"
        SELECT id, bookmark_type, article_id, place_id, folder_id
        FROM tb_bookmark
        WHERE user_id = $1
          AND ($2::text IS NULL OR bookmark_type = $2)
          AND ($3::bigint IS NULL OR folder_id = $3)
        ORDER BY created_at DESC
        LIMIT $4 OFFSET $5
        "#,
    )
    .bind(user_id)
    .bind(bookmark_type)
    .bind(folder_id)
    .bind(page_size)
    .bind(offset)
    .fetch_all(db)
    .await
    .context("북마크 목록 조회 중 오류가 발생했습니다.")?;

    let total: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)
        FROM tb_bookmark
        WHERE user_id = $1
          AND ($2::text IS NULL OR bookmark_type = $2)
          AND ($3::bigint IS NULL OR folder_id = $3)
        "#,
    )
    .bind(user_id)
    .bind(bookmark_type)
    .bind(folder_id)
    .fetch_one(db)
    .await
    .context("북마크 총 개수 조회 중 오류가 발생했습니다.")?;

    let bookmarks: Vec<BookmarkResponse> = rows
        .into_iter()
        .map(|r| BookmarkResponse {
            id: r.id,
            bookmark_type: r.bookmark_type,
            article_id: r.article_id,
            place_id: r.place_id,
            folder_id: r.folder_id,
        })
        .collect();

    let has_more = offset + (bookmarks.len() as i64) < total;

    Ok(BookmarkListResponse { bookmarks, has_more, total })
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
