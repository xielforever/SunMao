//! SSH 主机与主机组资产 API (`ssh_hosts` / `ssh_host_groups`)
//!
//! 为 `ssh_deploy` 步骤提供受管主机/主机组台账，并支持将探测通过 Docker/Podman 的主机一键纳管为 `docker_host` 容器集群。

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use tokio::task::JoinSet;
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::log_audit_full;
use crate::middleware::auth::{AuthUser, Claims};
use crate::middleware::rbac::require_global;
use sunmao_shared::dto::{
    AssetReferenceItem, AssetReferencesResponse, ContainerClusterResponse, CreateSshHostGroupRequest,
    CreateSshHostRequest, PromoteDockerClusterRequest, SshHostGroupMemberInput,
    SshHostGroupMemberResponse, SshHostGroupResponse, SshHostQuery, SshHostResponse,
    TestSshHostGroupItem, TestSshHostGroupResponse, TestSshHostRequest, TestSshHostResponse,
    UpdateSshHostGroupRequest, UpdateSshHostRequest,
};
use sunmao_shared::error::{AppError, AppResult};
use sunmao_shared::models::{SshHost, SshHostGroup};
use sunmao_shared::pipeline::PipelineDef;

#[derive(sqlx::FromRow)]
struct SshHostJoinRow {
    id: Uuid,
    name: String,
    address: String,
    port: i32,
    username: String,
    credential_id: Uuid,
    credential_name: Option<String>,
    env_tag: String,
    labels: serde_json::Value,
    scope: String,
    project_id: Option<Uuid>,
    project_name: Option<String>,
    description: String,
    os_info: Option<String>,
    docker_detected: bool,
    detected_runtime: Option<String>,
    last_tested_at: Option<chrono::DateTime<chrono::Utc>>,
    last_test_ok: Option<bool>,
    last_test_message: Option<String>,
    created_at: chrono::DateTime<chrono::Utc>,
    updated_at: chrono::DateTime<chrono::Utc>,
}

impl From<SshHostJoinRow> for SshHostResponse {
    fn from(r: SshHostJoinRow) -> Self {
        Self {
            id: r.id,
            name: r.name,
            address: r.address,
            port: r.port,
            username: r.username,
            credential_id: r.credential_id,
            credential_name: r.credential_name,
            env_tag: r.env_tag,
            labels: r.labels,
            scope: r.scope,
            project_id: r.project_id,
            project_name: r.project_name,
            description: r.description,
            os_info: r.os_info,
            docker_detected: r.docker_detected,
            detected_runtime: r.detected_runtime,
            last_tested_at: r.last_tested_at,
            last_test_ok: r.last_test_ok,
            last_test_message: r.last_test_message,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

fn normalize_scope(raw_scope: Option<&str>, project_id: Option<Uuid>) -> AppResult<(String, Option<Uuid>)> {
    let scope = raw_scope
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("global")
        .to_ascii_lowercase();
    match scope.as_str() {
        "global" => {
            if project_id.is_some() {
                return Err(AppError::Validation("global scope cannot set project_id".into()));
            }
            Ok(("global".to_string(), None))
        }
        "project" => {
            let pid = project_id.ok_or_else(|| {
                AppError::Validation("project scope requires project_id".into())
            })?;
            Ok(("project".to_string(), Some(pid)))
        }
        _ => Err(AppError::Validation("scope must be 'global' or 'project'".into())),
    }
}

fn validate_ssh_address(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation("address is required".into()));
    }
    if trimmed.starts_with('-') || trimmed.chars().any(char::is_whitespace) {
        return Err(AppError::Validation("invalid host address".into()));
    }
    Ok(trimmed.to_string())
}

fn validate_ssh_username(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    let user = if trimmed.is_empty() { "root" } else { trimmed };
    if user.starts_with('-') || user.chars().any(char::is_whitespace) {
        return Err(AppError::Validation("invalid SSH username".into()));
    }
    Ok(user.to_string())
}

async fn verify_ssh_credential(
    db: &sqlx::PgPool,
    cred_id: Uuid,
    host_scope: &str,
    host_project_id: Option<Uuid>,
) -> AppResult<()> {
    let row: Option<(String, String, Option<Uuid>, Vec<String>)> = sqlx::query_as(
        "SELECT c.cred_type, c.scope, c.project_id, ct.capabilities \
         FROM credentials c JOIN credential_types ct ON ct.type_key = c.cred_type \
         WHERE c.id = $1",
    )
    .bind(cred_id)
    .fetch_optional(db)
    .await?;
    let Some((ctype, c_scope, c_pid, caps)) = row else {
        return Err(AppError::Validation(format!("credential {cred_id} not found")));
    };
    if !caps.iter().any(|c| c == "ssh") {
        return Err(AppError::Validation(format!(
            "凭证类型 '{ctype}' 不具备 ssh 能力"
        )));
    }
    let scope_ok = c_scope == "global"
        || (host_scope == "project" && host_project_id.is_some() && c_pid == host_project_id);
    if !scope_ok {
        return Err(AppError::Forbidden(
            "主机不能绑定跨项目私有 SSH 凭证".into(),
        ));
    }
    Ok(())
}

async fn fetch_host_response(db: &sqlx::PgPool, id: Uuid) -> AppResult<SshHostResponse> {
    let row: SshHostJoinRow = sqlx::query_as(
        "SELECT h.id, h.name, h.address, h.port, h.username, h.credential_id, \
                c.name AS credential_name, h.env_tag, h.labels, h.scope, h.project_id, \
                p.name AS project_name, h.description, h.os_info, h.docker_detected, \
                h.detected_runtime, h.last_tested_at, h.last_test_ok, h.last_test_message, \
                h.created_at, h.updated_at \
         FROM ssh_hosts h \
         LEFT JOIN credentials c ON c.id = h.credential_id \
         LEFT JOIN projects p ON p.id = h.project_id \
         WHERE h.id = $1",
    )
    .bind(id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("ssh_host {id} not found")))?;
    Ok(SshHostResponse::from(row))
}

/// GET /api/hosts
pub async fn list_hosts(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Query(query): Query<SshHostQuery>,
) -> AppResult<Json<Vec<SshHostResponse>>> {
    require_global(auth.as_ref().map(|e| &e.0), "host.read")?;
    let mut qb = sqlx::QueryBuilder::new(
        "SELECT h.id, h.name, h.address, h.port, h.username, h.credential_id, \
                c.name AS credential_name, h.env_tag, h.labels, h.scope, h.project_id, \
                p.name AS project_name, h.description, h.os_info, h.docker_detected, \
                h.detected_runtime, h.last_tested_at, h.last_test_ok, h.last_test_message, \
                h.created_at, h.updated_at \
         FROM ssh_hosts h \
         LEFT JOIN credentials c ON c.id = h.credential_id \
         LEFT JOIN projects p ON p.id = h.project_id \
         WHERE 1=1",
    );
    if let Some(ref tag) = query.env_tag {
        let t = tag.trim();
        if !t.is_empty() {
            qb.push(" AND h.env_tag = ");
            qb.push_bind(t.to_string());
        }
    }
    if let Some(ref s) = query.scope {
        let st = s.trim().to_ascii_lowercase();
        if !st.is_empty() {
            qb.push(" AND h.scope = ");
            qb.push_bind(st);
        }
    }
    if let Some(pid) = query.project_id {
        qb.push(" AND (h.scope = 'global' OR h.project_id = ");
        qb.push_bind(pid);
        qb.push(")");
    }
    if let Some(ref q) = query.q {
        let qt = q.trim();
        if !qt.is_empty() {
            qb.push(" AND (h.name ILIKE ");
            qb.push_bind(format!("%{qt}%"));
            qb.push(" OR h.address ILIKE ");
            qb.push_bind(format!("%{qt}%"));
            qb.push(")");
        }
    }
    qb.push(" ORDER BY h.created_at DESC");

    let rows: Vec<SshHostJoinRow> = qb.build_query_as().fetch_all(&state.db).await?;
    Ok(Json(rows.into_iter().map(SshHostResponse::from).collect()))
}

/// GET /api/hosts/{id}
pub async fn get_host(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<SshHostResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "host.read")?;
    Ok(Json(fetch_host_response(&state.db, id).await?))
}

/// POST /api/hosts
pub async fn create_host(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<CreateSshHostRequest>,
) -> AppResult<(StatusCode, Json<SshHostResponse>)> {
    require_global(auth.as_ref().map(|e| &e.0), "host.manage")?;
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::Validation("name is required".into()));
    }
    let address = validate_ssh_address(&req.address)?;
    if !(1..=65535).contains(&req.port) {
        return Err(AppError::Validation("port must be between 1 and 65535".into()));
    }
    let username = validate_ssh_username(&req.username)?;
    let (scope, project_id) = normalize_scope(Some(&req.scope), req.project_id)?;
    if let Some(pid) = project_id {
        let exists: Option<Uuid> = sqlx::query_scalar("SELECT id FROM projects WHERE id = $1")
            .bind(pid)
            .fetch_optional(&state.db)
            .await?;
        if exists.is_none() {
            return Err(AppError::NotFound(format!("project {pid} not found")));
        }
    }
    verify_ssh_credential(&state.db, req.credential_id, &scope, project_id).await?;
    let labels = if req.labels.is_object() {
        req.labels
    } else {
        serde_json::json!({})
    };

    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO ssh_hosts \
         (name, address, port, username, credential_id, env_tag, labels, scope, project_id, description) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) \
         RETURNING id",
    )
    .bind(&name)
    .bind(&address)
    .bind(req.port)
    .bind(&username)
    .bind(req.credential_id)
    .bind(req.env_tag.trim())
    .bind(&labels)
    .bind(&scope)
    .bind(project_id)
    .bind(req.description.trim())
    .fetch_one(&state.db)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict(format!("ssh_host '{name}' already exists"));
            }
        }
        AppError::from(e)
    })?;

    let actor = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "create_ssh_host",
        "ssh_host",
        Some(&id.to_string()),
        &actor,
        "",
        serde_json::json!({ "name": name, "address": address, "port": req.port }),
    )
    .await;

    Ok((StatusCode::CREATED, Json(fetch_host_response(&state.db, id).await?)))
}

/// PUT /api/hosts/{id}
pub async fn update_host(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<UpdateSshHostRequest>,
) -> AppResult<Json<SshHostResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "host.manage")?;
    let existing: SshHost = sqlx::query_as("SELECT * FROM ssh_hosts WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("ssh_host {id} not found")))?;

    let next_name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&existing.name)
        .to_string();
    let next_addr = match req.address.as_deref() {
        Some(a) => validate_ssh_address(a)?,
        None => existing.address.clone(),
    };
    let next_port = req.port.unwrap_or(existing.port);
    if !(1..=65535).contains(&next_port) {
        return Err(AppError::Validation("port must be between 1 and 65535".into()));
    }
    let next_user = match req.username.as_deref() {
        Some(u) => validate_ssh_username(u)?,
        None => existing.username.clone(),
    };
    let (next_scope, next_project_id) = match (&req.scope, req.project_id) {
        (Some(s), p) => normalize_scope(Some(s), p.or(existing.project_id))?,
        (None, Some(p)) => normalize_scope(Some(&existing.scope), Some(p))?,
        (None, None) => (existing.scope.clone(), existing.project_id),
    };
    let next_cred_id = req.credential_id.unwrap_or(existing.credential_id);
    verify_ssh_credential(&state.db, next_cred_id, &next_scope, next_project_id).await?;
    let next_labels = req
        .labels
        .filter(|v| v.is_object())
        .unwrap_or(existing.labels);

    sqlx::query(
        "UPDATE ssh_hosts SET \
         name = $2, address = $3, port = $4, username = $5, credential_id = $6, \
         env_tag = COALESCE($7, env_tag), labels = $8, scope = $9, project_id = $10, \
         description = COALESCE($11, description), updated_at = now() \
         WHERE id = $1",
    )
    .bind(id)
    .bind(&next_name)
    .bind(&next_addr)
    .bind(next_port)
    .bind(&next_user)
    .bind(next_cred_id)
    .bind(req.env_tag.as_deref().map(str::trim))
    .bind(&next_labels)
    .bind(&next_scope)
    .bind(next_project_id)
    .bind(req.description.as_deref().map(str::trim))
    .execute(&state.db)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict(format!("ssh_host '{next_name}' already exists"));
            }
        }
        AppError::from(e)
    })?;

    let actor = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "update_ssh_host",
        "ssh_host",
        Some(&id.to_string()),
        &actor,
        "",
        serde_json::json!({ "name": next_name }),
    )
    .await;

    Ok(Json(fetch_host_response(&state.db, id).await?))
}

async fn collect_host_references(
    db: &sqlx::PgPool,
    id: Uuid,
    host_name: &str,
) -> AppResult<Vec<AssetReferenceItem>> {
    let mut refs = Vec::new();
    let grp_rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT g.id, g.name \
         FROM ssh_host_group_members m \
         JOIN ssh_host_groups g ON g.id = m.group_id \
         WHERE m.host_id = $1 ORDER BY g.name",
    )
    .bind(id)
    .fetch_all(db)
    .await?;
    for (gid, gname) in grp_rows {
        refs.push(AssetReferenceItem {
            kind: "ssh_host_group".to_string(),
            id: gid,
            name: gname,
            detail: None,
        });
    }

    let cluster_rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, name FROM container_clusters WHERE ssh_host_id = $1 ORDER BY name",
    )
    .bind(id)
    .fetch_all(db)
    .await?;
    for (cid, cname) in cluster_rows {
        refs.push(AssetReferenceItem {
            kind: "container_cluster".to_string(),
            id: cid,
            name: cname,
            detail: None,
        });
    }

    let pipeline_rows: Vec<(Uuid, String, String, serde_json::Value)> = sqlx::query_as(
        "SELECT pl.id, pl.name, p.name, pl.definition \
         FROM pipelines pl JOIN projects p ON p.id = pl.project_id \
         ORDER BY p.name, pl.name",
    )
    .fetch_all(db)
    .await?;
    for (pl_id, pl_name, proj_name, def_json) in pipeline_rows {
        if let Ok(def) = PipelineDef::from_json(&def_json) {
            let (_groups, host_names) = def.referenced_ssh_assets();
            if host_names.iter().any(|n| n == host_name) {
                refs.push(AssetReferenceItem {
                    kind: "pipeline".to_string(),
                    id: pl_id,
                    name: pl_name,
                    detail: Some(proj_name),
                });
            }
        }
    }

    Ok(refs)
}

/// GET /api/hosts/{id}/references
pub async fn host_references(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<AssetReferencesResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "host.read")?;
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM ssh_hosts WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?;
    let Some(name) = name else {
        return Err(AppError::NotFound(format!("ssh_host {id} not found")));
    };
    let references = collect_host_references(&state.db, id, &name).await?;
    Ok(Json(AssetReferencesResponse {
        resource_type: "ssh_host".to_string(),
        resource_id: id,
        resource_name: name,
        references,
    }))
}

/// DELETE /api/hosts/{id}
pub async fn delete_host(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
) -> AppResult<StatusCode> {
    require_global(auth.as_ref().map(|e| &e.0), "host.manage")?;
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM ssh_hosts WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?;
    let Some(name) = name else {
        return Err(AppError::NotFound(format!("ssh_host {id} not found")));
    };

    let refs = collect_host_references(&state.db, id, &name).await?;
    if !refs.is_empty() {
        let labels: Vec<String> = refs.iter().map(|r| format!("{}:{}", r.kind, r.name)).collect();
        return Err(AppError::Conflict(format!(
            "主机 '{}' 正被引用（{}），无法删除",
            name,
            labels.join("、")
        )));
    }

    sqlx::query("DELETE FROM ssh_hosts WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    let actor = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "delete_ssh_host",
        "ssh_host",
        Some(&id.to_string()),
        &actor,
        "",
        serde_json::json!({ "name": name }),
    )
    .await;

    Ok(StatusCode::NO_CONTENT)
}

struct TempKeyGuard(std::path::PathBuf);
impl Drop for TempKeyGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(unix)]
fn lock_key_permissions(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn lock_key_permissions(_path: &std::path::Path) {}

async fn load_ssh_private_key(db: &sqlx::PgPool, cred_id: Uuid) -> AppResult<String> {
    let row: Option<(serde_json::Value, Vec<String>)> = sqlx::query_as(
        "SELECT c.data, ct.capabilities \
         FROM credentials c JOIN credential_types ct ON ct.type_key = c.cred_type \
         WHERE c.id = $1",
    )
    .bind(cred_id)
    .fetch_optional(db)
    .await?;
    let Some((mut data, caps)) = row else {
        return Err(AppError::Validation(format!("credential {cred_id} not found")));
    };
    if !caps.iter().any(|c| c == "ssh") {
        return Err(AppError::Validation("selected credential does not have ssh capability".into()));
    }
    if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
        sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key)
            .map_err(|e| AppError::Internal(format!("decrypt credential error: {e}")))?;
    }
    let pk = data["private_key"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Validation("SSH credential missing private_key".into()))?;
    Ok(format!("{pk}\n"))
}

async fn run_ssh_host_probe(
    db: &sqlx::PgPool,
    address: &str,
    port: i32,
    username: &str,
    credential_id: Uuid,
) -> AppResult<TestSshHostResponse> {
    let pk = load_ssh_private_key(db, credential_id).await?;
    let key_path = std::env::temp_dir().join(format!("sunmao-host-probe-{}.key", Uuid::new_v4()));
    tokio::fs::write(&key_path, pk.as_bytes())
        .await
        .map_err(|e| AppError::Internal(format!("write temp ssh key failed: {e}")))?;
    lock_key_permissions(&key_path);
    let _guard = TempKeyGuard(key_path.clone());

    let start = Instant::now();
    let target = format!("{username}@{address}");
    let port_str = port.to_string();
    let remote_cmd = "uname -srm && if command -v docker >/dev/null 2>&1; then echo SUNMAO_RT=docker; elif command -v podman >/dev/null 2>&1; then echo SUNMAO_RT=podman; else echo SUNMAO_RT=none; fi";
    let key_str = key_path.to_string_lossy().to_string();
    let fut = tokio::process::Command::new("ssh")
        .args([
            "-i",
            &key_str,
            "-o",
            "StrictHostKeyChecking=no",
            "-o",
            "UserKnownHostsFile=/dev/null",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=8",
            "-p",
            &port_str,
            &target,
            remote_cmd,
        ])
        .output();

    let output = match tokio::time::timeout(Duration::from_secs(12), fut).await {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => {
            return Ok(TestSshHostResponse {
                ok: false,
                message: format!("无法启动 ssh 客户端: {e}"),
                os_info: None,
                docker_detected: false,
                detected_runtime: None,
                latency_ms: Some(start.elapsed().as_millis() as u64),
            });
        }
        Err(_) => {
            return Ok(TestSshHostResponse {
                ok: false,
                message: format!("SSH 连接 {target}:{port} 超时（12s）"),
                os_info: None,
                docker_detected: false,
                detected_runtime: None,
                latency_ms: Some(start.elapsed().as_millis() as u64),
            });
        }
    };

    let latency_ms = Some(start.elapsed().as_millis() as u64);
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Ok(TestSshHostResponse {
            ok: false,
            message: if stderr.is_empty() {
                format!("SSH 探测失败（退出码 {:?}）", output.status.code())
            } else {
                format!("SSH 探测失败：{stderr}")
            },
            os_info: None,
            docker_detected: false,
            detected_runtime: None,
            latency_ms,
        });
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut os_info = None;
    let mut detected_runtime = None;
    for line in stdout.lines() {
        let t = line.trim();
        if let Some(rt) = t.strip_prefix("SUNMAO_RT=") {
            if rt != "none" {
                detected_runtime = Some(rt.to_string());
            }
        } else if !t.is_empty() && os_info.is_none() {
            os_info = Some(t.to_string());
        }
    }
    let docker_detected = detected_runtime.is_some();
    let msg = match (&os_info, &detected_runtime) {
        (Some(os), Some(rt)) => format!("SSH 连通成功（{os}，检测到容器运行时 {rt}）"),
        (Some(os), None) => format!("SSH 连通成功（{os}，未检测到 docker/podman）"),
        _ => "SSH 连通成功".to_string(),
    };

    Ok(TestSshHostResponse {
        ok: true,
        message: msg,
        os_info,
        docker_detected,
        detected_runtime,
        latency_ms,
    })
}

/// POST /api/hosts/test-draft
pub async fn test_host_draft(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Json(req): Json<TestSshHostRequest>,
) -> AppResult<Json<TestSshHostResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "host.manage")?;
    let address = validate_ssh_address(&req.address)?;
    if !(1..=65535).contains(&req.port) {
        return Err(AppError::Validation("port must be between 1 and 65535".into()));
    }
    let username = validate_ssh_username(&req.username)?;
    Ok(Json(
        run_ssh_host_probe(&state.db, &address, req.port, &username, req.credential_id).await?,
    ))
}

/// POST /api/hosts/{id}/test
pub async fn test_host_existing(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<TestSshHostResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "host.manage")?;
    let host: SshHost = sqlx::query_as("SELECT * FROM ssh_hosts WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("ssh_host {id} not found")))?;

    let res = run_ssh_host_probe(
        &state.db,
        &host.address,
        host.port,
        &host.username,
        host.credential_id,
    )
    .await?;

    sqlx::query(
        "UPDATE ssh_hosts \
         SET os_info = COALESCE($2, os_info), docker_detected = $3, \
             detected_runtime = $4, last_tested_at = now(), \
             last_test_ok = $5, last_test_message = $6, updated_at = now() \
         WHERE id = $1",
    )
    .bind(id)
    .bind(&res.os_info)
    .bind(res.docker_detected)
    .bind(&res.detected_runtime)
    .bind(res.ok)
    .bind(&res.message)
    .execute(&state.db)
    .await?;

    Ok(Json(res))
}

/// POST /api/hosts/{id}/promote-docker-cluster
pub async fn promote_docker_cluster(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<PromoteDockerClusterRequest>,
) -> AppResult<(StatusCode, Json<ContainerClusterResponse>)> {
    require_global(auth.as_ref().map(|e| &e.0), "host.manage")?;
    require_global(auth.as_ref().map(|e| &e.0), "cluster.manage")?;

    let host: SshHost = sqlx::query_as("SELECT * FROM ssh_hosts WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("ssh_host {id} not found")))?;

    let cluster_name = req
        .cluster_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("docker-{}", host.name));

    let roles = req
        .roles
        .unwrap_or_else(|| vec!["build_runner".to_string(), "deploy_target".to_string()]);
    if roles.is_empty()
        || !roles
            .iter()
            .all(|r| matches!(r.as_str(), "build_runner" | "deploy_target"))
    {
        return Err(AppError::Validation(
            "roles must be non-empty subset of ['build_runner', 'deploy_target']".into(),
        ));
    }

    let runtime_adapter = req
        .runtime_adapter
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| match host.detected_runtime.as_deref() {
            Some("podman") => "ssh_cli_podman".to_string(),
            Some("docker") => "ssh_cli_docker".to_string(),
            _ => "auto".to_string(),
        });
    let docker_host_url = format!("ssh://{}@{}:{}", host.username, host.address, host.port);

    let cluster_id: Uuid = sqlx::query_scalar(
        "INSERT INTO container_clusters \
         (name, kind, description, docker_host, auth_mode, runtime_adapter, ssh_host_id, \
          roles, env_tag, labels, scope, project_id, workspace_mode, enabled, is_default) \
         VALUES ($1, 'docker_host', $2, $3, 'ssh_host', $4, $5, $6, $7, $8, $9, $10, 'local_hostpath', true, false) \
         RETURNING id",
    )
    .bind(&cluster_name)
    .bind(format!("由 SSH 主机 '{}' 一键纳管", host.name))
    .bind(&docker_host_url)
    .bind(&runtime_adapter)
    .bind(host.id)
    .bind(&roles)
    .bind(&host.env_tag)
    .bind(&host.labels)
    .bind(&host.scope)
    .bind(host.project_id)
    .fetch_one(&state.db)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict(format!("容器集群名 '{cluster_name}' 已存在"));
            }
        }
        AppError::from(e)
    })?;

    let actor = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "promote_host_to_docker_cluster",
        "container_cluster",
        Some(&cluster_id.to_string()),
        &actor,
        "",
        serde_json::json!({ "ssh_host_id": host.id, "cluster_name": cluster_name }),
    )
    .await;

    let resp = crate::handlers::clusters::fetch_one_response(&state.db, cluster_id).await?;
    Ok((StatusCode::CREATED, Json(resp)))
}

// ─── SSH Host Groups ──────────────────────────────────────────

async fn fetch_group_members_map(
    db: &sqlx::PgPool,
    group_ids: &[Uuid],
) -> AppResult<HashMap<Uuid, Vec<SshHostGroupMemberResponse>>> {
    let mut map: HashMap<Uuid, Vec<SshHostGroupMemberResponse>> = HashMap::new();
    if group_ids.is_empty() {
        return Ok(map);
    }

    #[derive(sqlx::FromRow)]
    struct MemberRow {
        group_id: Uuid,
        host_id: Uuid,
        host_name: String,
        address: String,
        port: i32,
        username: String,
        sort_order: i32,
        last_test_ok: Option<bool>,
    }

    let rows: Vec<MemberRow> = sqlx::query_as(
        "SELECT m.group_id, m.host_id, h.name AS host_name, h.address, h.port, h.username, \
                m.sort_order, h.last_test_ok \
         FROM ssh_host_group_members m \
         JOIN ssh_hosts h ON h.id = m.host_id \
         WHERE m.group_id = ANY($1) \
         ORDER BY m.sort_order ASC, h.name ASC",
    )
    .bind(group_ids)
    .fetch_all(db)
    .await?;

    for r in rows {
        map.entry(r.group_id)
            .or_default()
            .push(SshHostGroupMemberResponse {
                host_id: r.host_id,
                host_name: r.host_name,
                address: r.address,
                port: r.port,
                username: r.username,
                sort_order: r.sort_order,
                last_test_ok: r.last_test_ok,
            });
    }
    Ok(map)
}

async fn validate_group_members(
    db: &sqlx::PgPool,
    group_scope: &str,
    group_project_id: Option<Uuid>,
    members: &[SshHostGroupMemberInput],
) -> AppResult<Vec<SshHostGroupMemberInput>> {
    let mut deduped = Vec::new();
    let mut seen = HashSet::new();
    for m in members {
        if !seen.insert(m.host_id) {
            continue;
        }
        let row: Option<(String, String, Option<Uuid>)> =
            sqlx::query_as("SELECT name, scope, project_id FROM ssh_hosts WHERE id = $1")
                .bind(m.host_id)
                .fetch_optional(db)
                .await?;
        let Some((hname, h_scope, h_pid)) = row else {
            return Err(AppError::Validation(format!("ssh_host {} not found", m.host_id)));
        };
        let scope_ok = h_scope == "global"
            || (group_scope == "project" && group_project_id.is_some() && h_pid == group_project_id);
        if !scope_ok {
            return Err(AppError::Forbidden(format!(
                "主机 '{hname}' 作用域与主机组不兼容"
            )));
        }
        deduped.push(m.clone());
    }
    Ok(deduped)
}

async fn sync_group_members(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    group_id: Uuid,
    members: &[SshHostGroupMemberInput],
) -> AppResult<()> {
    sqlx::query("DELETE FROM ssh_host_group_members WHERE group_id = $1")
        .bind(group_id)
        .execute(&mut **tx)
        .await?;
    for m in members {
        sqlx::query(
            "INSERT INTO ssh_host_group_members (group_id, host_id, sort_order) VALUES ($1, $2, $3)",
        )
        .bind(group_id)
        .bind(m.host_id)
        .bind(m.sort_order)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn fetch_group_response(db: &sqlx::PgPool, id: Uuid) -> AppResult<SshHostGroupResponse> {
    #[derive(sqlx::FromRow)]
    struct GroupRow {
        id: Uuid,
        name: String,
        env_tag: String,
        description: String,
        scope: String,
        project_id: Option<Uuid>,
        project_name: Option<String>,
        created_at: chrono::DateTime<chrono::Utc>,
        updated_at: chrono::DateTime<chrono::Utc>,
    }
    let row: GroupRow = sqlx::query_as(
        "SELECT g.id, g.name, g.env_tag, g.description, g.scope, g.project_id, \
                p.name AS project_name, g.created_at, g.updated_at \
         FROM ssh_host_groups g LEFT JOIN projects p ON p.id = g.project_id \
         WHERE g.id = $1",
    )
    .bind(id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("ssh_host_group {id} not found")))?;

    let mut members_map = fetch_group_members_map(db, &[id]).await?;
    Ok(SshHostGroupResponse {
        id: row.id,
        name: row.name,
        env_tag: row.env_tag,
        description: row.description,
        scope: row.scope,
        project_id: row.project_id,
        project_name: row.project_name,
        members: members_map.remove(&id).unwrap_or_default(),
        created_at: row.created_at,
        updated_at: row.updated_at,
    })
}

/// GET /api/host-groups
pub async fn list_groups(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Query(query): Query<SshHostQuery>,
) -> AppResult<Json<Vec<SshHostGroupResponse>>> {
    require_global(auth.as_ref().map(|e| &e.0), "host.read")?;
    #[derive(sqlx::FromRow)]
    struct GroupRow {
        id: Uuid,
        name: String,
        env_tag: String,
        description: String,
        scope: String,
        project_id: Option<Uuid>,
        project_name: Option<String>,
        created_at: chrono::DateTime<chrono::Utc>,
        updated_at: chrono::DateTime<chrono::Utc>,
    }
    let mut qb = sqlx::QueryBuilder::new(
        "SELECT g.id, g.name, g.env_tag, g.description, g.scope, g.project_id, \
                p.name AS project_name, g.created_at, g.updated_at \
         FROM ssh_host_groups g LEFT JOIN projects p ON p.id = g.project_id WHERE 1=1",
    );
    if let Some(ref tag) = query.env_tag {
        let t = tag.trim();
        if !t.is_empty() {
            qb.push(" AND g.env_tag = ");
            qb.push_bind(t.to_string());
        }
    }
    if let Some(ref s) = query.scope {
        let st = s.trim().to_ascii_lowercase();
        if !st.is_empty() {
            qb.push(" AND g.scope = ");
            qb.push_bind(st);
        }
    }
    if let Some(pid) = query.project_id {
        qb.push(" AND (g.scope = 'global' OR g.project_id = ");
        qb.push_bind(pid);
        qb.push(")");
    }
    if let Some(ref q) = query.q {
        let qt = q.trim();
        if !qt.is_empty() {
            qb.push(" AND g.name ILIKE ");
            qb.push_bind(format!("%{qt}%"));
        }
    }
    qb.push(" ORDER BY g.created_at DESC");

    let rows: Vec<GroupRow> = qb.build_query_as().fetch_all(&state.db).await?;
    let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    let mut members_map = fetch_group_members_map(&state.db, &ids).await?;
    let items = rows
        .into_iter()
        .map(|r| SshHostGroupResponse {
            id: r.id,
            name: r.name,
            env_tag: r.env_tag,
            description: r.description,
            scope: r.scope,
            project_id: r.project_id,
            project_name: r.project_name,
            members: members_map.remove(&r.id).unwrap_or_default(),
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
        .collect();
    Ok(Json(items))
}

/// GET /api/host-groups/{id}
pub async fn get_group(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<SshHostGroupResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "host.read")?;
    Ok(Json(fetch_group_response(&state.db, id).await?))
}

/// POST /api/host-groups
pub async fn create_group(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<CreateSshHostGroupRequest>,
) -> AppResult<(StatusCode, Json<SshHostGroupResponse>)> {
    require_global(auth.as_ref().map(|e| &e.0), "host.manage")?;
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::Validation("name is required".into()));
    }
    let (scope, project_id) = normalize_scope(Some(&req.scope), req.project_id)?;
    let members = validate_group_members(&state.db, &scope, project_id, &req.members).await?;

    let mut tx = state.db.begin().await?;
    let gid: Uuid = sqlx::query_scalar(
        "INSERT INTO ssh_host_groups (name, env_tag, description, scope, project_id) \
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(&name)
    .bind(req.env_tag.trim())
    .bind(req.description.trim())
    .bind(&scope)
    .bind(project_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict(format!("ssh_host_group '{name}' already exists"));
            }
        }
        AppError::from(e)
    })?;
    sync_group_members(&mut tx, gid, &members).await?;
    tx.commit().await?;

    let actor = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "create_ssh_host_group",
        "ssh_host_group",
        Some(&gid.to_string()),
        &actor,
        "",
        serde_json::json!({ "name": name }),
    )
    .await;

    Ok((StatusCode::CREATED, Json(fetch_group_response(&state.db, gid).await?)))
}

/// PUT /api/host-groups/{id}
pub async fn update_group(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<UpdateSshHostGroupRequest>,
) -> AppResult<Json<SshHostGroupResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "host.manage")?;
    let existing: SshHostGroup = sqlx::query_as("SELECT * FROM ssh_host_groups WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("ssh_host_group {id} not found")))?;

    let next_name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&existing.name)
        .to_string();
    let (next_scope, next_project_id) = match (&req.scope, req.project_id) {
        (Some(s), p) => normalize_scope(Some(s), p.or(existing.project_id))?,
        (None, Some(p)) => normalize_scope(Some(&existing.scope), Some(p))?,
        (None, None) => (existing.scope.clone(), existing.project_id),
    };
    let members_opt = if let Some(ref ms) = req.members {
        Some(validate_group_members(&state.db, &next_scope, next_project_id, ms).await?)
    } else {
        None
    };

    let mut tx = state.db.begin().await?;
    sqlx::query(
        "UPDATE ssh_host_groups SET name = $2, env_tag = COALESCE($3, env_tag), \
         description = COALESCE($4, description), scope = $5, project_id = $6, updated_at = now() \
         WHERE id = $1",
    )
    .bind(id)
    .bind(&next_name)
    .bind(req.env_tag.as_deref().map(str::trim))
    .bind(req.description.as_deref().map(str::trim))
    .bind(&next_scope)
    .bind(next_project_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict(format!("ssh_host_group '{next_name}' already exists"));
            }
        }
        AppError::from(e)
    })?;
    if let Some(ref ms) = members_opt {
        sync_group_members(&mut tx, id, ms).await?;
    }
    tx.commit().await?;

    let actor = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "update_ssh_host_group",
        "ssh_host_group",
        Some(&id.to_string()),
        &actor,
        "",
        serde_json::json!({ "name": next_name }),
    )
    .await;

    Ok(Json(fetch_group_response(&state.db, id).await?))
}

async fn collect_group_pipeline_references(
    db: &sqlx::PgPool,
    group_name: &str,
) -> AppResult<Vec<AssetReferenceItem>> {
    let mut refs = Vec::new();
    let pipeline_rows: Vec<(Uuid, String, String, serde_json::Value)> = sqlx::query_as(
        "SELECT pl.id, pl.name, p.name, pl.definition \
         FROM pipelines pl JOIN projects p ON p.id = pl.project_id \
         ORDER BY p.name, pl.name",
    )
    .fetch_all(db)
    .await?;
    for (pl_id, pl_name, proj_name, def_json) in pipeline_rows {
        if let Ok(def) = PipelineDef::from_json(&def_json) {
            let (groups, _) = def.referenced_ssh_assets();
            if groups.iter().any(|g| g == group_name) {
                refs.push(AssetReferenceItem {
                    kind: "pipeline".to_string(),
                    id: pl_id,
                    name: pl_name,
                    detail: Some(proj_name),
                });
            }
        }
    }
    Ok(refs)
}

/// GET /api/host-groups/{id}/references
pub async fn group_references(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<AssetReferencesResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "host.read")?;
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM ssh_host_groups WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?;
    let Some(name) = name else {
        return Err(AppError::NotFound(format!("ssh_host_group {id} not found")));
    };
    let references = collect_group_pipeline_references(&state.db, &name).await?;
    Ok(Json(AssetReferencesResponse {
        resource_type: "ssh_host_group".to_string(),
        resource_id: id,
        resource_name: name,
        references,
    }))
}

/// DELETE /api/host-groups/{id}
pub async fn delete_group(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
) -> AppResult<StatusCode> {
    require_global(auth.as_ref().map(|e| &e.0), "host.manage")?;
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM ssh_host_groups WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?;
    let Some(name) = name else {
        return Err(AppError::NotFound(format!("ssh_host_group {id} not found")));
    };

    let refs = collect_group_pipeline_references(&state.db, &name).await?;
    if !refs.is_empty() {
        let labels: Vec<String> = refs.iter().map(|r| r.name.clone()).collect();
        return Err(AppError::Conflict(format!(
            "主机组 '{}' 正被流水线引用（{}），无法删除",
            name,
            labels.join("、")
        )));
    }

    sqlx::query("DELETE FROM ssh_host_groups WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    let actor = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "delete_ssh_host_group",
        "ssh_host_group",
        Some(&id.to_string()),
        &actor,
        "",
        serde_json::json!({ "name": name }),
    )
    .await;

    Ok(StatusCode::NO_CONTENT)
}

/// POST /api/host-groups/{id}/test
pub async fn test_group(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<TestSshHostGroupResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "host.manage")?;
    let exists: Option<Uuid> = sqlx::query_scalar("SELECT id FROM ssh_host_groups WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?;
    if exists.is_none() {
        return Err(AppError::NotFound(format!("ssh_host_group {id} not found")));
    }

    let hosts: Vec<SshHost> = sqlx::query_as(
        "SELECT h.* FROM ssh_host_group_members m \
         JOIN ssh_hosts h ON h.id = m.host_id \
         WHERE m.group_id = $1 \
         ORDER BY m.sort_order ASC, h.name ASC",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;

    if hosts.is_empty() {
        return Ok(Json(TestSshHostGroupResponse {
            ok: false,
            message: "主机组下尚未配置任何成员主机".to_string(),
            total: 0,
            passed: 0,
            results: vec![],
        }));
    }

    let mut set = JoinSet::new();
    for (idx, h) in hosts.into_iter().enumerate() {
        let db = state.db.clone();
        set.spawn(async move {
            let res = run_ssh_host_probe(&db, &h.address, h.port, &h.username, h.credential_id).await;
            (idx, h, res)
        });
    }

    let mut ordered: Vec<(usize, TestSshHostGroupItem)> = Vec::new();
    while let Some(joined) = set.join_next().await {
        let Ok((idx, h, res)) = joined else {
            continue;
        };
        let item = match res {
            Ok(probe) => {
                let _ = sqlx::query(
                    "UPDATE ssh_hosts SET os_info = COALESCE($2, os_info), docker_detected = $3, \
                     detected_runtime = $4, last_tested_at = now(), last_test_ok = $5, \
                     last_test_message = $6, updated_at = now() WHERE id = $1",
                )
                .bind(h.id)
                .bind(&probe.os_info)
                .bind(probe.docker_detected)
                .bind(&probe.detected_runtime)
                .bind(probe.ok)
                .bind(&probe.message)
                .execute(&state.db)
                .await;
                TestSshHostGroupItem {
                    host_id: h.id,
                    host_name: h.name,
                    address: h.address,
                    ok: probe.ok,
                    message: probe.message,
                    os_info: probe.os_info,
                }
            }
            Err(e) => TestSshHostGroupItem {
                host_id: h.id,
                host_name: h.name,
                address: h.address,
                ok: false,
                message: e.to_string(),
                os_info: None,
            },
        };
        ordered.push((idx, item));
    }
    ordered.sort_by_key(|(idx, _)| *idx);
    let results: Vec<TestSshHostGroupItem> = ordered.into_iter().map(|(_, i)| i).collect();
    let total = results.len();
    let passed = results.iter().filter(|r| r.ok).count();
    let all_ok = passed == total;
    Ok(Json(TestSshHostGroupResponse {
        ok: all_ok,
        message: format!("主机组并发探测完成：{passed}/{total} 台主机就绪"),
        total,
        passed,
        results,
    }))
}
