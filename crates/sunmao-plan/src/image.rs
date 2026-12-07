//! 镜像引用规范化、别名与 Mirror 重写、鉴权策略与目标架构归一化（零外部依赖纯逻辑）。

use std::collections::HashMap;

/// 环境级镜像鉴权模式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImageAuthPolicy {
    #[default]
    AutoByDomain,
    Public,
    LocalOnly,
    Explicit,
}

impl ImageAuthPolicy {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::AutoByDomain => "auto_by_domain",
            Self::Public => "public",
            Self::LocalOnly => "local_only",
            Self::Explicit => "explicit",
        }
    }
}

pub fn parse_image_auth_policy(raw: &str) -> Result<ImageAuthPolicy, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "auto_by_domain" => Ok(ImageAuthPolicy::AutoByDomain),
        "public" => Ok(ImageAuthPolicy::Public),
        "local_only" => Ok(ImageAuthPolicy::LocalOnly),
        "explicit" => Ok(ImageAuthPolicy::Explicit),
        other => Err(format!(
            "未知 image_auth_policy '{other}'：仅支持 auto_by_domain, public, local_only 或 explicit"
        )),
    }
}

/// 镜像拉取策略
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImagePullPolicy {
    #[default]
    IfNotPresent,
    Always,
    Never,
}

impl ImagePullPolicy {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::IfNotPresent => "if_not_present",
            Self::Always => "always",
            Self::Never => "never",
        }
    }
}

pub fn parse_image_pull_policy(raw: &str) -> Result<ImagePullPolicy, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "if_not_present" => Ok(ImagePullPolicy::IfNotPresent),
        "always" => Ok(ImagePullPolicy::Always),
        "never" => Ok(ImagePullPolicy::Never),
        other => Err(format!(
            "未知 pull_policy '{other}'：仅支持 if_not_present, always 或 never"
        )),
    }
}

/// 环境关联仓库摘要（供纯函数匹配）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryBindingPlan {
    pub credential_id: String,
    pub credential_name: String,
    pub registry_host: String,
    pub repo_prefix: String,
    pub priority: i32,
    pub is_default: bool,
    pub is_anonymous: bool,
}

/// 环境级 Image Profile 规划配置
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageProfilePlan {
    pub image_auth_policy: ImageAuthPolicy,
    pub pull_policy: ImagePullPolicy,
    pub git_clone_image: Option<String>,
    pub kaniko_image: Option<String>,
    pub helm_image: Option<String>,
    pub default_build_image: Option<String>,
    pub default_runtime_image: Option<String>,
    pub image_aliases: HashMap<String, String>,
    pub registry_mirrors: HashMap<String, String>,
    pub required_images: Vec<String>,
}

/// 规范化后的 OCI 镜像引用
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedImageRef {
    pub registry_host: String,
    pub repository: String,
    pub tag: Option<String>,
    pub digest: Option<String>,
    pub had_explicit_host: bool,
}

impl NormalizedImageRef {
    pub fn ref_suffix(&self) -> String {
        match (&self.tag, &self.digest) {
            (Some(t), Some(d)) => format!(":{t}@{d}"),
            (Some(t), None) => format!(":{t}"),
            (None, Some(d)) => format!("@{d}"),
            (None, None) => ":latest".to_string(),
        }
    }

    pub fn canonical(&self) -> String {
        format!("{}/{}{}", self.registry_host, self.repository, self.ref_suffix())
    }
}

/// 鉴权解析结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedAuth {
    StepExplicit {
        credential_name: String,
        registry_host: String,
    },
    EnvBinding {
        credential_id: String,
        credential_name: String,
        registry_host: String,
        is_anonymous: bool,
    },
    Anonymous,
    LocalOnly,
}

impl ResolvedAuth {
    pub fn credential_label(&self) -> Option<&str> {
        match self {
            Self::StepExplicit { credential_name, .. } => Some(credential_name.as_str()),
            Self::EnvBinding { credential_name, .. } => Some(credential_name.as_str()),
            Self::Anonymous | Self::LocalOnly => None,
        }
    }

    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::StepExplicit { .. } => "step_explicit",
            Self::EnvBinding { is_anonymous: true, .. } => "env_anonymous",
            Self::EnvBinding { is_anonymous: false, .. } => "env_binding",
            Self::Anonymous => "anonymous",
            Self::LocalOnly => "local_only",
        }
    }
}

/// 完整解析后的镜像决策结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedImage {
    pub original_image: String,
    pub aliased_image: String,
    pub effective_image: String,
    pub normalized_effective: NormalizedImageRef,
    pub local_candidates: Vec<String>,
    pub effective_pull_policy: ImagePullPolicy,
    pub auth: ResolvedAuth,
    pub skipped_mirror_for_explicit_cred: bool,
    pub mirror_applied: bool,
}

impl ResolvedImage {
    /// 格式化全链路可观测首行解析日志
    pub fn log_line(&self) -> String {
        let cred = self.auth.credential_label().unwrap_or("none");
        format!(
            "[image] resolved {} -> {} (cred={}, auth={}, policy={})",
            self.original_image,
            self.effective_image,
            cred,
            self.auth.kind_label(),
            self.effective_pull_policy.as_str()
        )
    }
}

pub fn normalize_registry_host_token(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    without_scheme
        .split('/')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

pub fn is_docker_hub_host(host: &str) -> bool {
    matches!(
        host.to_ascii_lowercase().as_str(),
        "docker.io" | "index.docker.io" | "registry-1.docker.io"
    )
}

pub fn hosts_match(a: &str, b: &str) -> bool {
    let al = a.trim().to_ascii_lowercase();
    let bl = b.trim().to_ascii_lowercase();
    !al.is_empty() && (al == bl || (is_docker_hub_host(&al) && is_docker_hub_host(&bl)))
}

/// 拆解并规范化 OCI 镜像引用：
/// - `nginx:alpine` -> `docker.io/library/nginx:alpine`
/// - `alpine/git:latest` -> `docker.io/alpine/git:latest`
/// - `harbor.corp:8443/team/sub/app@sha256:...` -> 保留端口、多层路径与摘要
pub fn normalize_image_ref(raw: &str) -> Result<NormalizedImageRef, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("镜像引用不能为空".to_string());
    }

    let (without_digest, digest) = match trimmed.split_once('@') {
        Some((left, dig)) => {
            if dig.is_empty() {
                return Err(format!("镜像引用 '{trimmed}' 缺少摘要值"));
            }
            (left, Some(dig.to_string()))
        }
        None => (trimmed, None),
    };

    // tag 出现在最后一个 '/' 之后
    let last_slash = without_digest.rfind('/');
    let (path_part, tag) = match without_digest.rfind(':') {
        Some(colon_idx) if last_slash.map(|s| colon_idx > s).unwrap_or(true) => {
            let t = &without_digest[colon_idx + 1..];
            if t.is_empty() {
                return Err(format!("镜像引用 '{trimmed}' 标签不能为空"));
            }
            (&without_digest[..colon_idx], Some(t.to_string()))
        }
        _ => (without_digest, if digest.is_none() { Some("latest".to_string()) } else { None }),
    };

    let segments: Vec<&str> = path_part.split('/').collect();
    if segments.is_empty() || segments.iter().any(|s| s.is_empty()) {
        return Err(format!("镜像引用 '{trimmed}' 路径格式非法"));
    }

    let first = segments[0];
    let has_explicit_host = segments.len() >= 2
        && (first.contains('.') || first.contains(':') || first.eq_ignore_ascii_case("localhost"));

    let (registry_host, repository) = if has_explicit_host {
        let host = first.to_ascii_lowercase();
        let repo = segments[1..].join("/");
        (host, repo)
    } else if segments.len() == 1 {
        ("docker.io".to_string(), format!("library/{}", segments[0]))
    } else {
        ("docker.io".to_string(), segments.join("/"))
    };

    Ok(NormalizedImageRef {
        registry_host,
        repository,
        tag,
        digest,
        had_explicit_host: has_explicit_host,
    })
}

fn has_unsafe_shell_chars(s: &str, allow_template_vars: bool) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if ch.is_control()
            || ch.is_whitespace()
            || matches!(ch, '\'' | '"' | ';' | '&' | '|' | '`' | '<' | '>' | '(' | ')' | '\\')
        {
            return true;
        }
        if ch == '$' {
            if !allow_template_vars {
                return true;
            }
            // 仅允许 `${VAR}` 形式
            if i + 1 >= bytes.len() || bytes[i + 1] != b'{' {
                return true;
            }
            let rest = &s[i + 2..];
            let Some(close) = rest.find('}') else {
                return true;
            };
            let var_name = &rest[..close];
            if var_name.is_empty()
                || !var_name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                return true;
            }
            i += 2 + close + 1;
            continue;
        }
        i += 1;
    }
    false
}

/// 严格校验镜像引用白名单（支持 `:port`、多层路径、`@sha256:...` 与可选 `${VAR}` 占位符）
pub fn validate_image_ref(raw: &str, allow_template_vars: bool) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("镜像引用不能为空".to_string());
    }
    if trimmed.starts_with('-') || trimmed.contains("..") || trimmed.contains("//") {
        return Err(format!("镜像引用 '{trimmed}' 包含非法序列"));
    }
    if has_unsafe_shell_chars(trimmed, allow_template_vars) {
        return Err(format!("镜像引用 '{trimmed}' 包含不安全字符"));
    }
    for ch in trimmed.chars() {
        if !(ch.is_ascii_alphanumeric()
            || matches!(ch, '.' | '_' | '-' | '/' | ':' | '@' | '$' | '{' | '}'))
        {
            return Err(format!("镜像引用 '{trimmed}' 包含非法字符 '{ch}'"));
        }
    }
    if !trimmed.contains("${") {
        let norm = normalize_image_ref(trimmed)?;
        if let Some(ref dig) = norm.digest {
            let valid_sha = dig
                .strip_prefix("sha256:")
                .is_some_and(|hex| hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()));
            if !valid_sha {
                return Err(format!(
                    "镜像摘要 '{dig}' 格式非法，必须为 sha256:<64位hex>"
                ));
            }
        }
    }
    Ok(trimmed.to_string())
}

/// 校验上游 Registry 域名键（如 `docker.io`、`harbor.corp:8443`）
pub fn validate_registry_host(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.contains("..")
        || trimmed.contains('/')
        || has_unsafe_shell_chars(&trimmed, false)
    {
        return Err(format!("Registry 域名 '{raw}' 非法"));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'))
    {
        return Err(format!("Registry 域名 '{raw}' 包含非法字符"));
    }
    if let Some((host, port_str)) = trimmed.split_once(':') {
        if host.is_empty() || port_str.is_empty() || port_str.parse::<u16>().is_err() {
            return Err(format!("Registry 域名端口 '{raw}' 非法"));
        }
    }
    Ok(trimmed)
}

/// 校验 Mirror 前缀（如 `harbor.corp:8443/proxy-dockerhub`）
pub fn validate_mirror_prefix(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.contains("..")
        || trimmed.contains("//")
        || trimmed.contains('@')
        || has_unsafe_shell_chars(trimmed, false)
    {
        return Err(format!("Mirror 前缀 '{raw}' 非法"));
    }
    if trimmed.contains("://") {
        return Err(format!("Mirror 前缀 '{raw}' 不应包含协议前缀 http(s)://"));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | ':'))
    {
        return Err(format!("Mirror 前缀 '{raw}' 包含非法字符"));
    }
    let first = trimmed.split('/').next().unwrap_or("");
    validate_registry_host(first)?;
    Ok(trimmed.to_string())
}

/// 校验完整 `ImageProfilePlan` 白名单安全性并规范化
pub fn validate_image_profile_plan(profile: &mut ImageProfilePlan) -> Result<(), String> {
    for slot in [
        &mut profile.git_clone_image,
        &mut profile.kaniko_image,
        &mut profile.helm_image,
        &mut profile.default_build_image,
        &mut profile.default_runtime_image,
    ] {
        if let Some(ref mut v) = slot {
            let trimmed = v.trim().to_string();
            if trimmed.is_empty() {
                *slot = None;
            } else {
                *v = validate_image_ref(&trimmed, false)?;
            }
        }
    }

    let mut clean_aliases = HashMap::with_capacity(profile.image_aliases.len());
    for (k, v) in &profile.image_aliases {
        let key = k.trim();
        let val = v.trim();
        if key.is_empty() && val.is_empty() {
            continue;
        }
        if key.is_empty()
            || key.starts_with('-')
            || key.contains("..")
            || has_unsafe_shell_chars(key, false)
        {
            return Err(format!("image_aliases 键 '{k}' 非法"));
        }
        let norm_val = validate_image_ref(val, false)?;
        clean_aliases.insert(key.to_string(), norm_val);
    }
    profile.image_aliases = clean_aliases;

    let mut clean_mirrors = HashMap::with_capacity(profile.registry_mirrors.len());
    for (k, v) in &profile.registry_mirrors {
        if k.trim().is_empty() && v.trim().is_empty() {
            continue;
        }
        let host = validate_registry_host(k)?;
        let prefix = validate_mirror_prefix(v)?;
        clean_mirrors.insert(host, prefix);
    }
    profile.registry_mirrors = clean_mirrors;

    let mut clean_required = Vec::with_capacity(profile.required_images.len());
    for img in &profile.required_images {
        let t = img.trim();
        if t.is_empty() {
            continue;
        }
        let valid = validate_image_ref(t, false)?;
        if !clean_required.contains(&valid) {
            clean_required.push(valid);
        }
    }
    profile.required_images = clean_required;

    Ok(())
}

fn push_unique_candidate(out: &mut Vec<String>, candidate: String) {
    let t = candidate.trim();
    if !t.is_empty() && !out.iter().any(|existing| existing == t) {
        out.push(t.to_string());
    }
}

fn find_mirror_prefix<'a>(
    mirrors: &'a HashMap<String, String>,
    host: &str,
) -> Option<&'a str> {
    for (k, v) in mirrors {
        if hosts_match(k, host) {
            let trimmed = v.trim().trim_end_matches('/');
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

fn match_binding_for_norm<'a>(
    norm: &NormalizedImageRef,
    bindings: &'a [RegistryBindingPlan],
) -> Option<&'a RegistryBindingPlan> {
    let repo_lower = norm.repository.to_ascii_lowercase();
    let mut best: Option<(usize, i32, bool, usize, &'a RegistryBindingPlan)> = None;

    for (idx, b) in bindings.iter().enumerate() {
        let b_host = normalize_registry_host_token(&b.registry_host);
        if b_host.is_empty() || !hosts_match(&b_host, &norm.registry_host) {
            continue;
        }
        let p = b.repo_prefix.trim().trim_matches('/').to_ascii_lowercase();
        let prefix_len = if p.is_empty() {
            0usize
        } else if repo_lower == p || repo_lower.starts_with(&format!("{p}/")) {
            100 + p.len()
        } else {
            continue;
        };

        let better = match best {
            None => true,
            Some((best_plen, best_prio, best_def, best_idx, _)) => {
                (prefix_len, -b.priority, b.is_default, usize::MAX - idx)
                    > (best_plen, -best_prio, best_def, usize::MAX - best_idx)
            }
        };
        if better {
            best = Some((prefix_len, b.priority, b.is_default, idx, b));
        }
    }

    best.map(|(_, _, _, _, b)| b)
}

/// 核心镜像解析函数：
/// 1. 规范化 + 匹配 `image_aliases`
/// 2. 显式凭证域名冲突保护（显式凭证 host 等于镜像 host 时跳过 `registry_mirrors`）
/// 3. 应用 `registry_mirrors` 前缀重写
/// 4. 计算有效 `pull_policy` 与不遮蔽本地预装镜像的 `local_candidates`
/// 5. 按 `image_auth_policy` 与 `(registry_host, repo_prefix)` 解析鉴权来源
pub fn resolve_image(
    raw_image: &str,
    explicit_cred: Option<(&str, Option<&str>)>,
    step_pull_policy: Option<&str>,
    profile: &ImageProfilePlan,
    bindings: &[RegistryBindingPlan],
) -> Result<ResolvedImage, String> {
    let original = raw_image.trim().to_string();
    if original.is_empty() {
        return Err("镜像引用不能为空".to_string());
    }

    // Step 1: Alias matching (exact first, then canonical normalized key)
    let orig_norm = normalize_image_ref(&original)?;
    let aliased = profile
        .image_aliases
        .get(&original)
        .or_else(|| profile.image_aliases.get(&orig_norm.canonical()))
        .cloned()
        .unwrap_or_else(|| original.clone());
    let aliased_norm = normalize_image_ref(&aliased)?;

    // Step 2: Explicit credential guard before Mirror rewrite
    let explicit_norm = explicit_cred.and_then(|(name, host_opt)| {
        let cname = name.trim();
        if cname.is_empty() {
            None
        } else {
            let chost = host_opt
                .map(normalize_registry_host_token)
                .filter(|h| !h.is_empty());
            Some((cname.to_string(), chost))
        }
    });

    let mut skipped_mirror_for_explicit_cred = false;
    let mut mirror_applied = false;
    let effective_image = if let Some((_, Some(ref cred_host))) = explicit_norm {
        if hosts_match(cred_host, &aliased_norm.registry_host) {
            if find_mirror_prefix(&profile.registry_mirrors, &aliased_norm.registry_host).is_some()
            {
                skipped_mirror_for_explicit_cred = true;
            }
            aliased.clone()
        } else if let Some(prefix) =
            find_mirror_prefix(&profile.registry_mirrors, &aliased_norm.registry_host)
        {
            mirror_applied = true;
            format!(
                "{}/{}{}",
                prefix,
                aliased_norm.repository,
                aliased_norm.ref_suffix()
            )
        } else {
            aliased.clone()
        }
    } else if let Some(prefix) =
        find_mirror_prefix(&profile.registry_mirrors, &aliased_norm.registry_host)
    {
        mirror_applied = true;
        format!(
            "{}/{}{}",
            prefix,
            aliased_norm.repository,
            aliased_norm.ref_suffix()
        )
    } else {
        aliased.clone()
    };

    let normalized_effective = normalize_image_ref(&effective_image)?;

    // Step 3: Pull policy resolution + offline guard
    let parsed_step_pull = match step_pull_policy.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw_p) => Some(parse_image_pull_policy(raw_p)?),
        None => None,
    };
    let is_offline = profile.pull_policy == ImagePullPolicy::Never
        || profile.image_auth_policy == ImageAuthPolicy::LocalOnly;
    let effective_pull_policy = if is_offline {
        if parsed_step_pull == Some(ImagePullPolicy::Always) {
            return Err(format!(
                "环境处于离线策略（{}/{}），禁止步骤对镜像 '{}' 强制 pull_policy=always",
                profile.image_auth_policy.as_str(),
                profile.pull_policy.as_str(),
                original
            ));
        }
        ImagePullPolicy::Never
    } else {
        parsed_step_pull.unwrap_or(profile.pull_policy)
    };

    // Step 4: Local inspect candidates (offline/local_only must inspect original & aliased names before/alongside mirror rewrite)
    let mut local_candidates = Vec::new();
    if is_offline {
        push_unique_candidate(&mut local_candidates, original.clone());
        push_unique_candidate(&mut local_candidates, aliased.clone());
        push_unique_candidate(&mut local_candidates, aliased_norm.canonical());
        push_unique_candidate(&mut local_candidates, effective_image.clone());
    } else {
        push_unique_candidate(&mut local_candidates, effective_image.clone());
        if !mirror_applied {
            push_unique_candidate(&mut local_candidates, aliased.clone());
        }
    }

    // Step 5: Auth resolution
    let auth = if let Some((cred_name, cred_host_opt)) = explicit_norm {
        ResolvedAuth::StepExplicit {
            credential_name: cred_name,
            registry_host: cred_host_opt.unwrap_or_else(|| normalized_effective.registry_host.clone()),
        }
    } else {
        match profile.image_auth_policy {
            ImageAuthPolicy::LocalOnly => ResolvedAuth::LocalOnly,
            ImageAuthPolicy::Public => ResolvedAuth::Anonymous,
            ImageAuthPolicy::AutoByDomain => {
                if let Some(matched) = match_binding_for_norm(&normalized_effective, bindings) {
                    ResolvedAuth::EnvBinding {
                        credential_id: matched.credential_id.clone(),
                        credential_name: matched.credential_name.clone(),
                        registry_host: normalize_registry_host_token(&matched.registry_host),
                        is_anonymous: matched.is_anonymous,
                    }
                } else if let Some(def) = bindings.iter().find(|b| b.is_default) {
                    let def_host = normalize_registry_host_token(&def.registry_host);
                    // 若默认仓域名已知且目标镜像显式指定了其他私有域名，则不把默认仓凭据误用于无关第三方私有仓；
                    // 若目标为 Docker Hub 短名或未指定域名，或默认仓未填域名，可使用默认仓兜底。
                    if !normalized_effective.had_explicit_host || def_host.is_empty() || hosts_match(&def_host, &normalized_effective.registry_host) {
                        ResolvedAuth::EnvBinding {
                            credential_id: def.credential_id.clone(),
                            credential_name: def.credential_name.clone(),
                            registry_host: if def_host.is_empty() {
                                normalized_effective.registry_host.clone()
                            } else {
                                def_host
                            },
                            is_anonymous: def.is_anonymous,
                        }
                    } else {
                        ResolvedAuth::Anonymous
                    }
                } else {
                    ResolvedAuth::Anonymous
                }
            }
            ImageAuthPolicy::Explicit => {
                if let Some(matched) = match_binding_for_norm(&normalized_effective, bindings) {
                    if matched.is_anonymous {
                        return Err(format!(
                            "环境处于强制鉴权模式 (explicit)，镜像 '{}' 仅匹配到匿名仓库 '{}'，已拦截拉取",
                            effective_image, matched.credential_name
                        ));
                    }
                    ResolvedAuth::EnvBinding {
                        credential_id: matched.credential_id.clone(),
                        credential_name: matched.credential_name.clone(),
                        registry_host: normalize_registry_host_token(&matched.registry_host),
                        is_anonymous: false,
                    }
                } else {
                    return Err(format!(
                        "环境处于强制鉴权模式 (explicit)，镜像 '{}' 未命中步骤显式凭证或环境绑定认证仓库，已拦截以防误拉公网同名镜像",
                        effective_image
                    ));
                }
            }
        }
    };

    Ok(ResolvedImage {
        original_image: original,
        aliased_image: aliased,
        effective_image,
        normalized_effective,
        local_candidates,
        effective_pull_policy,
        auth,
        skipped_mirror_for_explicit_cred,
        mirror_applied,
    })
}

/// 将远端 `uname -m` 映射为标准 Docker/OCI `--platform` 值
pub fn normalize_target_platform(uname_m: &str) -> String {
    match uname_m.trim().to_ascii_lowercase().as_str() {
        "x86_64" | "amd64" => "linux/amd64".to_string(),
        "aarch64" | "arm64" => "linux/arm64".to_string(),
        "armv7l" | "armhf" | "arm" => "linux/arm/v7".to_string(),
        "ppc64le" => "linux/ppc64le".to_string(),
        "s390x" => "linux/s390x".to_string(),
        "loongarch64" => "linux/loong64".to_string(),
        _ => "linux/amd64".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(
        id: &str,
        name: &str,
        host: &str,
        prefix: &str,
        priority: i32,
        is_default: bool,
    ) -> RegistryBindingPlan {
        RegistryBindingPlan {
            credential_id: id.to_string(),
            credential_name: name.to_string(),
            registry_host: host.to_string(),
            repo_prefix: prefix.to_string(),
            priority,
            is_default,
            is_anonymous: false,
        }
    }

    #[test]
    fn normalize_handles_short_two_seg_port_multi_seg_and_sha256() {
        let a = normalize_image_ref("nginx:alpine").unwrap();
        assert_eq!(a.registry_host, "docker.io");
        assert_eq!(a.repository, "library/nginx");
        assert_eq!(a.tag.as_deref(), Some("alpine"));
        assert!(!a.had_explicit_host);
        assert_eq!(a.canonical(), "docker.io/library/nginx:alpine");

        let b = normalize_image_ref("alpine/git").unwrap();
        assert_eq!(b.registry_host, "docker.io");
        assert_eq!(b.repository, "alpine/git");
        assert_eq!(b.tag.as_deref(), Some("latest"));

        let c = normalize_image_ref(
            "harbor.corp.local:8443/team/sub/app@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        )
        .unwrap();
        assert_eq!(c.registry_host, "harbor.corp.local:8443");
        assert_eq!(c.repository, "team/sub/app");
        assert!(c.tag.is_none());
        assert!(c.digest.as_deref().unwrap().starts_with("sha256:"));
        assert!(c.had_explicit_host);
    }

    #[test]
    fn whitelist_validators_reject_injection_and_accept_valid_refs() {
        assert!(validate_image_ref("harbor.corp:8443/team/sub/app:1.2.3", false).is_ok());
        assert!(validate_image_ref(
            "ghcr.io/org/app@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            false
        )
        .is_ok());
        assert!(validate_image_ref("swr.example/${ORG}/app:${TAG}", true).is_ok());
        assert!(validate_image_ref("swr.example/${ORG}/app:${TAG}", false).is_err());
        assert!(validate_image_ref("nginx; rm -rf /", false).is_err());
        assert!(validate_image_ref("nginx$(id)", true).is_err());
        assert!(validate_image_ref("-oProxyCommand=id", false).is_err());
        assert!(validate_mirror_prefix("harbor.corp:8443/proxy-dockerhub").is_ok());
        assert!(validate_mirror_prefix("https://harbor.corp/proxy").is_err());
        assert!(validate_registry_host("harbor.corp:8443").is_ok());
        assert!(validate_registry_host("harbor.corp/sub").is_err());
    }

    #[test]
    fn alias_and_mirror_rewrite_with_explicit_cred_guard() {
        let mut profile = ImageProfilePlan::default();
        profile
            .image_aliases
            .insert("go".into(), "golang:1.23".into());
        profile
            .registry_mirrors
            .insert("docker.io".into(), "harbor.corp/proxy-dockerhub".into());
        profile
            .registry_mirrors
            .insert("ghcr.io".into(), "harbor.corp/proxy-ghcr".into());

        let bindings = vec![binding("1", "harbor-cred", "harbor.corp", "", 100, true)];

        // Without explicit cred -> alias + mirror applied + matched harbor-cred
        let r1 = resolve_image("go", None, None, &profile, &bindings).unwrap();
        assert_eq!(r1.aliased_image, "golang:1.23");
        assert_eq!(
            r1.effective_image,
            "harbor.corp/proxy-dockerhub/library/golang:1.23"
        );
        assert!(r1.mirror_applied);
        assert_eq!(r1.auth.credential_label(), Some("harbor-cred"));

        // Explicit ghcr cred matching ghcr.io -> skips ghcr mirror rewrite!
        let r2 = resolve_image(
            "ghcr.io/org/tool:v1",
            Some(("ghcr-token", Some("ghcr.io"))),
            None,
            &profile,
            &bindings,
        )
        .unwrap();
        assert_eq!(r2.effective_image, "ghcr.io/org/tool:v1");
        assert!(r2.skipped_mirror_for_explicit_cred);
        assert!(!r2.mirror_applied);
        assert_eq!(r2.auth.credential_label(), Some("ghcr-token"));

        // Explicit mirror-host cred -> still allows mirror rewrite
        let r3 = resolve_image(
            "ghcr.io/org/tool:v1",
            Some(("harbor-cred", Some("harbor.corp"))),
            None,
            &profile,
            &bindings,
        )
        .unwrap();
        assert_eq!(r3.effective_image, "harbor.corp/proxy-ghcr/org/tool:v1");
        assert!(r3.mirror_applied);
    }

    #[test]
    fn local_only_and_never_preserve_original_candidates_and_reject_always() {
        let mut profile = ImageProfilePlan {
            image_auth_policy: ImageAuthPolicy::LocalOnly,
            pull_policy: ImagePullPolicy::Never,
            ..Default::default()
        };
        profile
            .registry_mirrors
            .insert("docker.io".into(), "harbor.corp/proxy".into());

        let r = resolve_image("nginx:alpine", None, None, &profile, &[]).unwrap();
        assert_eq!(r.effective_pull_policy, ImagePullPolicy::Never);
        assert_eq!(r.auth, ResolvedAuth::LocalOnly);
        assert_eq!(r.local_candidates[0], "nginx:alpine");
        assert!(r
            .local_candidates
            .contains(&"docker.io/library/nginx:alpine".to_string()));
        assert!(r
            .local_candidates
            .contains(&"harbor.corp/proxy/library/nginx:alpine".to_string()));

        // Step pull_policy=always rejected in offline mode
        assert!(resolve_image("nginx:alpine", None, Some("always"), &profile, &[]).is_err());
    }

    #[test]
    fn longest_prefix_priority_and_explicit_policy_work() {
        let bindings = vec![
            binding("1", "harbor-root", "harbor.corp", "", 10, true),
            binding("2", "harbor-team-a", "harbor.corp", "team-a", 100, false),
            binding("3", "harbor-team-a-sub", "harbor.corp", "team-a/sub", 200, false),
        ];

        let p_auto = ImageProfilePlan::default();
        let r = resolve_image("harbor.corp/team-a/sub/app:1", None, None, &p_auto, &bindings).unwrap();
        assert_eq!(r.auth.credential_label(), Some("harbor-team-a-sub"));

        let p_exp = ImageProfilePlan {
            image_auth_policy: ImageAuthPolicy::Explicit,
            ..Default::default()
        };
        // Bound repo passes
        assert!(resolve_image("harbor.corp/team-a/app:1", None, None, &p_exp, &bindings).is_ok());
        // Unbound public image blocked in explicit mode
        assert!(resolve_image("nginx:alpine", None, None, &p_exp, &bindings).is_err());
        // Unbound public image with step explicit cred passes
        assert!(
            resolve_image("nginx:alpine", Some(("dh-cred", Some("docker.io"))), None, &p_exp, &bindings)
                .is_ok()
        );
    }

    #[test]
    fn target_platform_normalization_maps_arches() {
        assert_eq!(normalize_target_platform("x86_64"), "linux/amd64");
        assert_eq!(normalize_target_platform("aarch64"), "linux/arm64");
        assert_eq!(normalize_target_platform("arm64"), "linux/arm64");
        assert_eq!(normalize_target_platform("armv7l"), "linux/arm/v7");
    }
}
