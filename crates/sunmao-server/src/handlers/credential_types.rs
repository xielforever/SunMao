//! 凭证类型元模型模板 API (`GET/POST /api/credential-types`, `PUT/DELETE /api/credential-types/{type_key}`)

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use std::collections::{HashMap, HashSet};

use crate::app_state::AppState;
use crate::middleware::audit::log_audit_full;
use crate::middleware::auth::{AuthUser, Claims};
use crate::middleware::rbac::require_global;
use sunmao_shared::credential_types::{
    derive_custom_capabilities, validate_category, validate_field_defs, validate_tone,
    validate_type_key, CredentialFieldDef, CredentialType,
};
use sunmao_shared::dto::{
    CreateCredentialTypeRequest, CredentialTypeQuery, CredentialTypeResponse,
    UpdateCredentialTypeRequest,
};
use sunmao_shared::error::{AppError, AppResult};

/// GET /api/credential-types
pub async fn list(
    State(state): State<AppState>,
    Query(query): Query<CredentialTypeQuery>,
) -> AppResult<Json<Vec<CredentialTypeResponse>>> {
    let mut qb = sqlx::QueryBuilder::new(
        "SELECT ct.type_key, ct.label, ct.category, ct.tone, ct.description, ct.capabilities, \
                ct.schema_version, ct.fields, ct.injection_defaults, ct.test_driver, ct.is_builtin, \
                ct.created_at, ct.updated_at, COALESCE(COUNT(c.id), 0)::bigint AS credential_count \
         FROM credential_types ct \
         LEFT JOIN credentials c ON c.cred_type = ct.type_key \
         WHERE 1=1",
    );

    if let Some(ref cat) = query.category {
        let trimmed = cat.trim();
        if !trimmed.is_empty() {
            qb.push(" AND ct.category = ");
            qb.push_bind(trimmed.to_ascii_lowercase());
        }
    }
    if let Some(ref cap) = query.capability {
        let trimmed = cap.trim();
        if !trimmed.is_empty() {
            qb.push(" AND ");
            qb.push_bind(trimmed.to_string());
            qb.push(" = ANY(ct.capabilities)");
        }
    }

    qb.push(
        " GROUP BY ct.type_key, ct.label, ct.category, ct.tone, ct.description, ct.capabilities, \
                   ct.schema_version, ct.fields, ct.injection_defaults, ct.test_driver, ct.is_builtin, \
                   ct.created_at, ct.updated_at \
          ORDER BY ct.is_builtin DESC, ct.category ASC, ct.type_key ASC",
    );

    let rows = qb
        .build_query_as::<(
            String,
            String,
            String,
            String,
            String,
            Vec<String>,
            i16,
            serde_json::Value,
            serde_json::Value,
            Option<String>,
            bool,
            chrono::DateTime<chrono::Utc>,
            chrono::DateTime<chrono::Utc>,
            i64,
        )>()
        .fetch_all(&state.db)
        .await?;

    let items = rows
        .into_iter()
        .map(
            |(
                type_key,
                label,
                category,
                tone,
                description,
                capabilities,
                schema_version,
                fields,
                injection_defaults,
                test_driver,
                is_builtin,
                created_at,
                updated_at,
                credential_count,
            )| {
                CredentialTypeResponse::from_model(
                    CredentialType {
                        type_key,
                        label,
                        category,
                        tone,
                        description,
                        capabilities,
                        schema_version,
                        fields,
                        injection_defaults,
                        test_driver,
                        is_builtin,
                        created_at,
                        updated_at,
                    },
                    credential_count,
                )
            },
        )
        .collect();

    Ok(Json(items))
}

/// POST /api/credential-types
pub async fn create(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<CreateCredentialTypeRequest>,
) -> AppResult<(StatusCode, Json<CredentialTypeResponse>)> {
    require_global(auth.as_ref().map(|e| &e.0), "credential.manage")?;

    let type_key = req.type_key.trim().to_string();
    validate_type_key(&type_key)?;

    let label = req.label.trim().to_string();
    if label.is_empty() {
        return Err(AppError::Validation("label 不能为空".into()));
    }
    let category = if req.category.trim().is_empty() {
        "custom".to_string()
    } else {
        validate_category(&req.category)?
    };
    let tone = validate_tone(&req.tone)?;
    validate_field_defs(&req.fields)?;

    let capabilities = derive_custom_capabilities(&req.fields);
    let fields_json = serde_json::to_value(&req.fields)
        .map_err(|e| AppError::Validation(format!("序列化 fields 失败: {e}")))?;
    let injection_defaults = req
        .injection_defaults
        .unwrap_or_else(|| serde_json::json!({}));

    let created = sqlx::query_as::<_, CredentialType>(
        "INSERT INTO credential_types \
            (type_key, label, category, tone, description, capabilities, schema_version, fields, injection_defaults, test_driver, is_builtin) \
         VALUES ($1, $2, $3, $4, $5, $6, 1, $7, $8, NULL, false) \
         RETURNING type_key, label, category, tone, description, capabilities, schema_version, fields, injection_defaults, test_driver, is_builtin, created_at, updated_at",
    )
    .bind(&type_key)
    .bind(&label)
    .bind(&category)
    .bind(&tone)
    .bind(req.description.trim())
    .bind(&capabilities)
    .bind(&fields_json)
    .bind(&injection_defaults)
    .fetch_one(&state.db)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict(format!("凭证类型 '{type_key}' 已存在"));
            }
        }
        AppError::from(e)
    })?;

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "create_credential_type",
        "credential_type",
        Some(&type_key),
        &username,
        "",
        serde_json::json!({ "type_key": &type_key, "label": &label, "capabilities": &capabilities }),
    )
    .await;

    Ok((
        StatusCode::CREATED,
        Json(CredentialTypeResponse::from_model(created, 0)),
    ))
}

/// PUT /api/credential-types/{type_key}
pub async fn update(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    claims: Option<Extension<Claims>>,
    Path(type_key): Path<String>,
    Json(req): Json<UpdateCredentialTypeRequest>,
) -> AppResult<Json<CredentialTypeResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "credential.manage")?;

    let key = type_key.trim();
    let existing: Option<CredentialType> = sqlx::query_as(
        "SELECT type_key, label, category, tone, description, capabilities, schema_version, fields, injection_defaults, test_driver, is_builtin, created_at, updated_at \
         FROM credential_types WHERE type_key = $1",
    )
    .bind(key)
    .fetch_optional(&state.db)
    .await?;

    let Some(existing) = existing else {
        return Err(AppError::NotFound(format!("凭证类型 '{key}' 不存在")));
    };
    if existing.is_builtin {
        return Err(AppError::Validation(format!(
            "内置凭证类型 '{}' 不允许修改 Schema",
            key
        )));
    }

    let instance_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM credentials WHERE cred_type = $1")
            .bind(key)
            .fetch_one(&state.db)
            .await?;

    let new_label = match req.label {
        Some(ref l) => {
            let trimmed = l.trim();
            if trimmed.is_empty() {
                return Err(AppError::Validation("label 不能为空".into()));
            }
            trimmed.to_string()
        }
        None => existing.label.clone(),
    };
    let new_tone = match req.tone {
        Some(ref t) => validate_tone(t)?,
        None => existing.tone.clone(),
    };
    let new_desc = req
        .description
        .map(|d| d.trim().to_string())
        .unwrap_or_else(|| existing.description.clone());
    let new_inj = req
        .injection_defaults
        .unwrap_or_else(|| existing.injection_defaults.clone());

    let old_fields = existing.parsed_fields()?;
    let (new_fields_json, new_caps, next_version) = if let Some(ref new_fields) = req.fields {
        validate_field_defs(new_fields)?;
        if instance_count > 0 {
            ensure_safe_schema_evolution(&old_fields, new_fields)?;
        }
        let caps = derive_custom_capabilities(new_fields);
        let json = serde_json::to_value(new_fields)
            .map_err(|e| AppError::Validation(format!("序列化 fields 失败: {e}")))?;
        (json, caps, existing.schema_version + 1)
    } else {
        (
            existing.fields.clone(),
            existing.capabilities.clone(),
            existing.schema_version,
        )
    };

    let updated = sqlx::query_as::<_, CredentialType>(
        "UPDATE credential_types \
         SET label = $2, tone = $3, description = $4, capabilities = $5, schema_version = $6, \
             fields = $7, injection_defaults = $8, updated_at = now() \
         WHERE type_key = $1 \
         RETURNING type_key, label, category, tone, description, capabilities, schema_version, fields, injection_defaults, test_driver, is_builtin, created_at, updated_at",
    )
    .bind(key)
    .bind(&new_label)
    .bind(&new_tone)
    .bind(&new_desc)
    .bind(&new_caps)
    .bind(next_version)
    .bind(&new_fields_json)
    .bind(&new_inj)
    .fetch_one(&state.db)
    .await?;

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "update_credential_type",
        "credential_type",
        Some(key),
        &username,
        "",
        serde_json::json!({ "type_key": key, "label": &new_label, "schema_version": next_version }),
    )
    .await;

    Ok(Json(CredentialTypeResponse::from_model(
        updated,
        instance_count,
    )))
}

/// 当自定义类型已被凭证实例引用时，保护既有字段不被破坏性删除或篡改敏感性
fn ensure_safe_schema_evolution(
    old_fields: &[CredentialFieldDef],
    new_fields: &[CredentialFieldDef],
) -> AppResult<()> {
    let new_map: HashMap<&str, &CredentialFieldDef> =
        new_fields.iter().map(|f| (f.key.as_str(), f)).collect();
    let old_keys: HashSet<&str> = old_fields.iter().map(|f| f.key.as_str()).collect();

    for old in old_fields {
        let Some(updated) = new_map.get(old.key.as_str()) else {
            return Err(AppError::Conflict(format!(
                "该类型已有凭证实例，禁止删除字段 '{}'",
                old.key
            )));
        };
        if updated.secret != old.secret {
            return Err(AppError::Conflict(format!(
                "该类型已有凭证实例，禁止修改字段 '{}' 的敏感属性（会导致密文状态不一致）",
                old.key
            )));
        }
        if (updated.input_type == "kv") != (old.input_type == "kv") {
            return Err(AppError::Conflict(format!(
                "该类型已有凭证实例，禁止在 kv 与固定字段间切换 ('{}')",
                old.key
            )));
        }
    }

    for f in new_fields {
        if !old_keys.contains(f.key.as_str()) && f.required && f.default.is_none() {
            return Err(AppError::Conflict(format!(
                "该类型已有凭证实例，新增必填字段 '{}' 必须同时提供默认值或设为非必填",
                f.key
            )));
        }
    }

    Ok(())
}

/// DELETE /api/credential-types/{type_key}
pub async fn remove(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    claims: Option<Extension<Claims>>,
    Path(type_key): Path<String>,
) -> AppResult<StatusCode> {
    require_global(auth.as_ref().map(|e| &e.0), "credential.manage")?;

    let key = type_key.trim();
    let existing: Option<(bool,)> =
        sqlx::query_as("SELECT is_builtin FROM credential_types WHERE type_key = $1")
            .bind(key)
            .fetch_optional(&state.db)
            .await?;

    let Some((is_builtin,)) = existing else {
        return Err(AppError::NotFound(format!("凭证类型 '{key}' 不存在")));
    };
    if is_builtin {
        return Err(AppError::Validation(format!(
            "内置凭证类型 '{}' 不允许删除",
            key
        )));
    }

    let instance_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM credentials WHERE cred_type = $1")
            .bind(key)
            .fetch_one(&state.db)
            .await?;
    if instance_count > 0 {
        return Err(AppError::Conflict(format!(
            "凭证类型 '{}' 仍被 {} 条凭证实例引用，请先删除或迁移相关凭证",
            key, instance_count
        )));
    }

    sqlx::query("DELETE FROM credential_types WHERE type_key = $1")
        .bind(key)
        .execute(&state.db)
        .await?;

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "delete_credential_type",
        "credential_type",
        Some(key),
        &username,
        "",
        serde_json::json!({ "type_key": key }),
    )
    .await;

    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_field(key: &str, secret: bool, required: bool) -> CredentialFieldDef {
        CredentialFieldDef {
            key: key.into(),
            label: key.into(),
            input_type: "text".into(),
            required,
            secret,
            default: None,
            options: None,
            placeholder: None,
            help: None,
            visible_when: None,
            env_name: None,
            filename_field: None,
        }
    }

    #[test]
    fn test_schema_evolution_guards() {
        let old = vec![mk_field("endpoint", false, true), mk_field("sk", true, true)];

        // Adding an optional field is allowed
        let mut add_opt = old.clone();
        add_opt.push(mk_field("bucket", false, false));
        assert!(ensure_safe_schema_evolution(&old, &add_opt).is_ok());

        // Removing existing field is rejected
        let removed = vec![mk_field("endpoint", false, true)];
        assert!(ensure_safe_schema_evolution(&old, &removed).is_err());

        // Flipping secret flag is rejected
        let flipped = vec![mk_field("endpoint", true, true), mk_field("sk", true, true)];
        assert!(ensure_safe_schema_evolution(&old, &flipped).is_err());

        // Adding new required field without default is rejected
        let mut add_req = old.clone();
        add_req.push(mk_field("region", false, true));
        assert!(ensure_safe_schema_evolution(&old, &add_req).is_err());
    }
}
