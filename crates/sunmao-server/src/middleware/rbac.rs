//! Jenkins 风格权限矩阵（全局权限 + 项目级权限）判定中间件

use sqlx::PgPool;
use std::collections::BTreeSet;
use uuid::Uuid;

use crate::middleware::auth::AuthUser;
use sunmao_shared::dto::{GLOBAL_PERMISSIONS, PROJECT_PERMISSIONS};
use sunmao_shared::error::{AppError, AppResult};

/// 校验全局权限标识是否合法
pub fn is_valid_global_perm(perm: &str) -> bool {
    GLOBAL_PERMISSIONS.contains(&perm)
}

/// 校验项目级权限标识是否合法
pub fn is_valid_project_perm(perm: &str) -> bool {
    PROJECT_PERMISSIONS.contains(&perm)
}

/// 判断当前请求凭据（JWT 或 PAT scopes）是否允许指定权限标识
pub fn token_allows(user: &AuthUser, perm: &str) -> bool {
    match &user.token_scopes {
        None => true,
        Some(scopes) => scopes.iter().any(|s| s == "*" || s == perm),
    }
}

/// 判定用户是否具备指定全局权限（含隐含读权限、超级管理员放行与 PAT 作用域交集约束）
pub fn has_global_perm(user: &AuthUser, perm: &str) -> bool {
    if !token_allows(user, perm) {
        return false;
    }
    if user.is_admin {
        return true;
    }
    if perm == "overall.read" {
        return true;
    }
    if user.global_permissions.iter().any(|p| p == perm) {
        return true;
    }
    match perm {
        "project.read_all" => user.global_permissions.iter().any(|p| p == "project.manage_all"),
        "credential.read" => user.global_permissions.iter().any(|p| p == "credential.manage"),
        "toolchain.read" => user.global_permissions.iter().any(|p| p == "toolchain.manage"),
        "registry.read" => user.global_permissions.iter().any(|p| p == "registry.manage"),
        "git_provider.read" => user.global_permissions.iter().any(|p| p == "git_provider.manage"),
        "cluster.read" => user.global_permissions.iter().any(|p| p == "cluster.manage"),
        "host.read" => user.global_permissions.iter().any(|p| p == "host.manage"),
        "template.read" => user.global_permissions.iter().any(|p| p == "template.manage"),
        _ => false,
    }
}

/// 合并全局权限与项目显式权限，计算用户在某项目上的有效项目权限集合
pub fn compute_effective_project_perms(
    user: &AuthUser,
    inherit_global: bool,
    explicit: &[String],
) -> Vec<String> {
    if user.is_admin || (inherit_global && has_global_perm(user, "project.manage_all")) {
        return PROJECT_PERMISSIONS
            .iter()
            .filter(|p| token_allows(user, p))
            .map(|s| (*s).to_string())
            .collect();
    }

    let mut set: BTreeSet<String> = explicit
        .iter()
        .filter(|p| is_valid_project_perm(p))
        .cloned()
        .collect();

    if inherit_global && has_global_perm(user, "project.read_all") {
        set.insert("project.read".to_string());
    }

    // 任一项目写/执行权限隐含可读权限，避免配置出"能改但看不见"的死态
    let has_any_write = set.iter().any(|p| p != "project.read");
    if has_any_write {
        set.insert("project.read".to_string());
    }

    set.into_iter()
        .filter(|p| token_allows(user, p))
        .collect()
}

/// 校验全局权限；当 `auth` 为 `None`（即 `auth.enabled = false` 开发模式）时放行
pub fn require_global(auth: Option<&AuthUser>, perm: &str) -> AppResult<()> {
    let Some(user) = auth else {
        return Ok(());
    };
    if has_global_perm(user, perm) {
        Ok(())
    } else {
        Err(AppError::Forbidden(format!(
            "missing global permission '{perm}'"
        )))
    }
}

/// 查询当前用户在指定项目上的有效权限集合
pub async fn effective_project_perms(
    db: &PgPool,
    auth: Option<&AuthUser>,
    project_id: Uuid,
) -> AppResult<Vec<String>> {
    let Some(user) = auth else {
        return Ok(PROJECT_PERMISSIONS.iter().map(|s| (*s).to_string()).collect());
    };

    let inherit: Option<bool> = sqlx::query_scalar(
        "SELECT inherit_global_permissions FROM projects WHERE id = $1",
    )
    .bind(project_id)
    .fetch_optional(db)
    .await?;

    let Some(inherit_global) = inherit else {
        return Err(AppError::NotFound(format!("project {project_id} not found")));
    };

    if user.is_admin {
        return Ok(PROJECT_PERMISSIONS
            .iter()
            .filter(|p| token_allows(user, p))
            .map(|s| (*s).to_string())
            .collect());
    }

    let explicit: Option<Vec<String>> = sqlx::query_scalar(
        "SELECT permissions FROM project_permissions WHERE project_id = $1 AND user_id = $2",
    )
    .bind(project_id)
    .bind(user.id)
    .fetch_optional(db)
    .await?;

    Ok(compute_effective_project_perms(
        user,
        inherit_global,
        &explicit.unwrap_or_default(),
    ))
}

/// 校验项目级权限
pub async fn require_project(
    db: &PgPool,
    auth: Option<&AuthUser>,
    project_id: Uuid,
    perm: &str,
) -> AppResult<()> {
    if auth.is_none() {
        return Ok(());
    }
    let perms = effective_project_perms(db, auth, project_id).await?;
    if perms.iter().any(|p| p == perm) {
        Ok(())
    } else {
        Err(AppError::Forbidden(format!(
            "missing project permission '{perm}' on project {project_id}"
        )))
    }
}

/// 校验管道所属项目的权限，并返回所属 `project_id`
pub async fn require_pipeline(
    db: &PgPool,
    auth: Option<&AuthUser>,
    pipeline_id: Uuid,
    perm: &str,
) -> AppResult<Uuid> {
    let project_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT project_id FROM pipelines WHERE id = $1",
    )
    .bind(pipeline_id)
    .fetch_optional(db)
    .await?;

    let Some(pid) = project_id else {
        return Err(AppError::NotFound(format!("pipeline {pipeline_id} not found")));
    };
    require_project(db, auth, pid, perm).await?;
    Ok(pid)
}

/// 校验构建所属项目的权限，并返回所属 `project_id`
pub async fn require_build(
    db: &PgPool,
    auth: Option<&AuthUser>,
    build_id: Uuid,
    perm: &str,
) -> AppResult<Uuid> {
    let project_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT pl.project_id FROM builds b JOIN pipelines pl ON pl.id = b.pipeline_id WHERE b.id = $1",
    )
    .bind(build_id)
    .fetch_optional(db)
    .await?;

    let Some(pid) = project_id else {
        return Err(AppError::NotFound(format!("build {build_id} not found")));
    };
    require_project(db, auth, pid, perm).await?;
    Ok(pid)
}

/// 计算当前用户可见的项目 ID 列表；返回 `None` 表示全量可见
pub async fn visible_project_ids(
    db: &PgPool,
    auth: Option<&AuthUser>,
) -> AppResult<Option<Vec<Uuid>>> {
    let Some(user) = auth else {
        return Ok(None);
    };
    if user.is_admin {
        return Ok(None);
    }
    let has_global_project_read = has_global_perm(user, "project.read_all");
    let rows: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT p.id
         FROM projects p
         LEFT JOIN project_permissions pp
           ON pp.project_id = p.id AND pp.user_id = $1
         WHERE ($2 AND p.inherit_global_permissions)
            OR COALESCE(array_length(pp.permissions, 1), 0) > 0",
    )
    .bind(user.id)
    .bind(has_global_project_read)
    .fetch_all(db)
    .await?;

    Ok(Some(rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_user(is_admin: bool, global_permissions: &[&str]) -> AuthUser {
        AuthUser {
            id: Uuid::nil(),
            username: "tester".to_string(),
            display_name: "Tester".to_string(),
            email: String::new(),
            is_admin,
            global_permissions: global_permissions.iter().map(|s| (*s).to_string()).collect(),
            token_version: 1,
            token_scopes: None,
        }
    }

    #[test]
    fn test_global_permission_implications() {
        let admin = make_user(true, &[]);
        assert!(has_global_perm(&admin, "user.manage"));
        assert!(has_global_perm(&admin, "project.manage_all"));

        let dev = make_user(
            false,
            &["project.create", "credential.manage", "cluster.read", "registry.manage"],
        );
        assert!(has_global_perm(&dev, "overall.read"));
        assert!(has_global_perm(&dev, "credential.read"));
        assert!(has_global_perm(&dev, "credential.manage"));
        assert!(has_global_perm(&dev, "cluster.read"));
        assert!(!has_global_perm(&dev, "cluster.manage"));
        assert!(has_global_perm(&dev, "registry.read"));
        assert!(!has_global_perm(&dev, "toolchain.read"));
        assert!(!has_global_perm(&dev, "environment.read"));
        assert!(!has_global_perm(&dev, "user.manage"));
    }

    #[test]
    fn test_project_matrix_inherit_and_override() {
        let reader = make_user(false, &["project.read_all"]);
        // 继承全局读
        let p1 = compute_effective_project_perms(&reader, true, &[]);
        assert_eq!(p1, vec!["project.read".to_string()]);
        // 关闭继承后，仅看显式权限
        let p2 = compute_effective_project_perms(&reader, false, &[]);
        assert!(p2.is_empty());
        // 显式赋予 build.trigger 时自动隐含 project.read
        let p3 = compute_effective_project_perms(&reader, false, &["build.trigger".to_string()]);
        assert_eq!(p3, vec!["build.trigger".to_string(), "project.read".to_string()]);

        // 全局 manage_all 在开启继承时具备全部项目权限，关闭继承时也受本项目矩阵约束
        let manager = make_user(false, &["project.manage_all"]);
        assert_eq!(
            compute_effective_project_perms(&manager, true, &[]).len(),
            PROJECT_PERMISSIONS.len()
        );
        assert!(compute_effective_project_perms(&manager, false, &[]).is_empty());
    }

    #[test]
    fn test_pat_scope_intersection_restricts_admin_and_regular_user() {
        let mut scoped_admin = make_user(true, &[]);
        scoped_admin.token_scopes = Some(vec!["build.trigger".to_string(), "project.read".to_string()]);
        assert!(!has_global_perm(&scoped_admin, "user.manage"));
        assert!(!has_global_perm(&scoped_admin, "overall.read"));
        let perms = compute_effective_project_perms(&scoped_admin, true, &[]);
        assert_eq!(perms, vec!["project.read".to_string(), "build.trigger".to_string()]);

        let mut scoped_dev = make_user(false, &["credential.manage"]);
        scoped_dev.token_scopes = Some(vec!["credential.read".to_string()]);
        assert!(has_global_perm(&scoped_dev, "credential.read"));
        assert!(!has_global_perm(&scoped_dev, "credential.manage"));
        // 用户自身没有 user.manage，即使 PAT scopes 写上也不能越权获得
        scoped_dev.token_scopes = Some(vec!["user.manage".to_string()]);
        assert!(!has_global_perm(&scoped_dev, "user.manage"));
    }
}
