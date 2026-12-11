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
    pub helm_images: HashMap<String, String>,
    pub default_build_image: Option<String>,
    pub default_runtime_image: Option<String>,
    pub image_aliases: HashMap<String, String>,
    pub registry_mirrors: HashMap<String, String>,
    pub required_images: Vec<String>,
}

impl ImageProfilePlan {
    /// 将平台工具链基线的全局 Mirror / Alias / Helm 版本映射合并到环境配置底层（集群自身同名 Key 优先）
    pub fn merge_global_baseline(
        &mut self,
        global_mirrors: &HashMap<String, String>,
        global_aliases: &HashMap<String, String>,
        global_helm_images: &HashMap<String, String>,
    ) {
        for (k, v) in global_mirrors {
            self.registry_mirrors
                .entry(k.clone())
                .or_insert_with(|| v.clone());
        }
        for (k, v) in global_aliases {
            self.image_aliases
                .entry(k.clone())
                .or_insert_with(|| v.clone());
        }
        for (k, v) in global_helm_images {
            self.helm_images
                .entry(k.clone())
                .or_insert_with(|| v.clone());
        }
    }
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

/// 流水线静态提取出的单条镜像分析输入（零外部依赖纯结构）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineImageInput {
    pub step_name: String,
    pub step_type: String,
    pub role: String,
    pub raw_image: String,
    pub is_default_slot: bool,
    pub explicit_credential: Option<String>,
    pub explicit_credential_host: Option<String>,
    pub pull_policy: Option<String>,
    pub is_build_artifact: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageDependencyKind {
    StaticDependency,
    DynamicArtifact,
}

impl ImageDependencyKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::StaticDependency => "static_dependency",
            Self::DynamicArtifact => "dynamic_artifact",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineImageAnalysisItem {
    pub step_name: String,
    pub step_type: String,
    pub role: String,
    pub dependency_kind: ImageDependencyKind,
    pub original_image: String,
    pub resolved_image: String,
    pub registry_host: Option<String>,
    pub credential_name: Option<String>,
    pub auth_source: Option<String>,
    pub pull_policy: String,
    /// `OK` | `WARN` | `BLOCKED` | `SKIPPED`
    pub status: String,
    pub detail: String,
}

fn posix_quote_arg(raw: &str) -> String {
    format!("'{}'", raw.replace('\'', "'\"'\"'"))
}

fn resolve_slot_override(input: &PipelineImageInput, profile: &ImageProfilePlan) -> String {
    if !input.is_default_slot {
        return input.raw_image.trim().to_string();
    }
    let override_opt = match input.role.as_str() {
        "tool_git" => profile.git_clone_image.as_deref(),
        "tool_kaniko" => profile.kaniko_image.as_deref(),
        "tool_helm" => profile.helm_image.as_deref(),
        "runtime" => profile
            .default_runtime_image
            .as_deref()
            .or(profile.default_build_image.as_deref()),
        _ => None,
    };
    override_opt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| input.raw_image.trim())
        .to_string()
}

fn extract_static_host_and_repo_hint(raw: &str) -> (Option<String>, String) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (None, String::new());
    }
    if !trimmed.contains("${") {
        if let Ok(n) = normalize_image_ref(trimmed) {
            return (Some(n.registry_host), n.repository);
        }
    }
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() >= 2 {
        let first = parts[0].trim();
        if !first.is_empty()
            && !first.contains("${")
            && (first.contains('.') || first.contains(':') || first.eq_ignore_ascii_case("localhost"))
        {
            let host = normalize_registry_host_token(first);
            if !host.is_empty() {
                let mut static_segs = Vec::new();
                for seg in &parts[1..] {
                    if seg.contains("${") {
                        if let Some((prefix_before_var, _)) = seg.split_once("${") {
                            let clean = prefix_before_var.trim_matches('/');
                            if !clean.is_empty() {
                                static_segs.push(clean);
                            }
                        }
                        break;
                    }
                    let clean = seg.split(':').next().unwrap_or(seg).trim();
                    if !clean.is_empty() {
                        static_segs.push(clean);
                    }
                }
                return (Some(host), static_segs.join("/").to_ascii_lowercase());
            }
        }
    }
    (None, String::new())
}

fn extract_static_host_hint(raw: &str) -> Option<String> {
    extract_static_host_and_repo_hint(raw).0
}

fn match_binding_by_host_and_repo<'a>(
    host: &str,
    repo: &str,
    bindings: &'a [RegistryBindingPlan],
) -> Option<&'a RegistryBindingPlan> {
    let mut best: Option<(usize, i32, bool, usize, &'a RegistryBindingPlan)> = None;
    for (idx, b) in bindings.iter().enumerate() {
        let b_host = normalize_registry_host_token(&b.registry_host);
        if b_host.is_empty() || !hosts_match(&b_host, host) {
            continue;
        }
        let prefix = b.repo_prefix.trim().trim_matches('/').to_ascii_lowercase();
        let prefix_len = if prefix.is_empty() {
            0
        } else if repo == prefix || repo.starts_with(&format!("{prefix}/")) {
            prefix.len() + 1
        } else {
            continue;
        };
        let candidate = (prefix_len, b.priority, b.is_default, idx, b);
        let replace = match best {
            None => true,
            Some((best_len, best_prio, best_def, best_idx, _)) => {
                candidate.0 > best_len
                    || (candidate.0 == best_len
                        && (candidate.1 < best_prio
                            || (candidate.1 == best_prio
                                && ((candidate.2 && !best_def)
                                    || (candidate.2 == best_def && candidate.3 < best_idx)))))
            }
        };
        if replace {
            best = Some(candidate);
        }
    }
    best.map(|(_, _, _, _, b)| b)
}

/// 纯函数：对流水线提取的镜像执行环境变量替换/槽位覆盖/Mirror重写/凭据匹配及「动静分离」判定
pub fn analyze_pipeline_images(
    inputs: &[PipelineImageInput],
    profile: &ImageProfilePlan,
    bindings: &[RegistryBindingPlan],
    is_host_env: bool,
) -> Vec<PipelineImageAnalysisItem> {
    let mut out = Vec::with_capacity(inputs.len());
    for input in inputs {
        let effective_raw = resolve_slot_override(input, profile);
        let is_dynamic = input.is_build_artifact || effective_raw.contains("${");
        let dependency_kind = if is_dynamic {
            ImageDependencyKind::DynamicArtifact
        } else {
            ImageDependencyKind::StaticDependency
        };
        let explicit_arg = input
            .explicit_credential
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|c| (c, input.explicit_credential_host.as_deref()));

        if is_host_env {
            let (status, detail) = if input.step_type == "shell" && !input.is_default_slot {
                (
                    "WARN".to_string(),
                    format!(
                        "Host 直接执行环境将忽略显式镜像 '{}'，运行期将在宿主机直接执行 sh（可开启 strict_image_runtime 拦截）",
                        effective_raw
                    ),
                )
            } else {
                (
                    "SKIPPED".to_string(),
                    "Host 直接执行环境不使用容器镜像".to_string(),
                )
            };
            out.push(PipelineImageAnalysisItem {
                step_name: input.step_name.clone(),
                step_type: input.step_type.clone(),
                role: input.role.clone(),
                dependency_kind,
                original_image: effective_raw.clone(),
                resolved_image: effective_raw,
                registry_host: None,
                credential_name: explicit_arg.map(|(c, _)| c.to_string()),
                auth_source: None,
                pull_policy: input
                    .pull_policy
                    .as_deref()
                    .unwrap_or(profile.pull_policy.as_str())
                    .to_string(),
                status,
                detail,
            });
            continue;
        }

        if effective_raw.contains("${") {
            let (parsed_host, repo_hint) = extract_static_host_and_repo_hint(&effective_raw);
            let host_hint = parsed_host.or_else(|| {
                input
                    .explicit_credential_host
                    .as_deref()
                    .map(normalize_registry_host_token)
                    .filter(|s| !s.is_empty())
            });
            let (cred_name, auth_source, status, detail) = if let Some((cname, _chost)) = explicit_arg
            {
                (
                    Some(cname.to_string()),
                    Some("step_explicit".to_string()),
                    "OK".to_string(),
                    format!(
                        "动态构建/参数化镜像，已显式指定凭证 '{}'（不要求预先存在于仓库）",
                        cname
                    ),
                )
            } else if profile.image_auth_policy == ImageAuthPolicy::LocalOnly {
                (
                    None,
                    Some("local_only".to_string()),
                    "WARN".to_string(),
                    "当前环境为 local_only 离线模式，运行期含变量镜像将仅检查本地节点缓存"
                        .to_string(),
                )
            } else if profile.image_auth_policy == ImageAuthPolicy::Public {
                (
                    None,
                    Some("anonymous".to_string()),
                    "OK".to_string(),
                    "包含运行期变量，将于触发时按 public 策略匿名拉取（无需预先存在）".to_string(),
                )
            } else {
                let matched_binding = host_hint
                    .as_deref()
                    .and_then(|h| match_binding_by_host_and_repo(h, &repo_hint, bindings));
                if let Some(b) = matched_binding {
                    (
                        Some(b.credential_name.clone()),
                        Some(if b.is_anonymous { "env_anonymous" } else { "env_binding" }.to_string()),
                        "OK".to_string(),
                        format!(
                            "动态镜像引用（不要求预先存在），命中环境仓库凭证 '{}'",
                            b.credential_name
                        ),
                    )
                } else if profile.image_auth_policy == ImageAuthPolicy::Explicit {
                    (
                        None,
                        None,
                        "BLOCKED".to_string(),
                        "环境处于强制鉴权模式 (explicit)，动态镜像缺少可匹配的静态绑定仓库或显式凭证"
                            .to_string(),
                    )
                } else if let Some(def) = bindings.iter().find(|b| b.is_default) {
                    (
                        Some(def.credential_name.clone()),
                        Some("env_binding".to_string()),
                        "OK".to_string(),
                        format!(
                            "动态镜像引用（不要求预先存在），将回退环境默认仓库 '{}'",
                            def.credential_name
                        ),
                    )
                } else {
                    (
                        None,
                        Some("anonymous".to_string()),
                        "OK".to_string(),
                        "包含运行期变量（不要求预先存在），构建时按实际值匹配仓库认证"
                            .to_string(),
                    )
                }
            };

            out.push(PipelineImageAnalysisItem {
                step_name: input.step_name.clone(),
                step_type: input.step_type.clone(),
                role: input.role.clone(),
                dependency_kind: ImageDependencyKind::DynamicArtifact,
                original_image: effective_raw.clone(),
                resolved_image: effective_raw,
                registry_host: host_hint,
                credential_name: cred_name,
                auth_source,
                pull_policy: input
                    .pull_policy
                    .as_deref()
                    .unwrap_or(profile.pull_policy.as_str())
                    .to_string(),
                status,
                detail,
            });
            continue;
        }

        // Static string or static build artifact
        let step_pull_override = if input.is_build_artifact && input.role == "build_destination" {
            None
        } else {
            input.pull_policy.as_deref()
        };

        match resolve_image(
            &effective_raw,
            explicit_arg,
            step_pull_override,
            profile,
            bindings,
        ) {
            Ok(resolved) => {
                let cred_name = resolved.auth.credential_label().map(str::to_string);
                let auth_src = resolved.auth.kind_label().to_string();
                let pull_str = resolved.effective_pull_policy.as_str().to_string();
                let reg_host = Some(resolved.normalized_effective.registry_host.clone());

                let (status, detail) = if dependency_kind == ImageDependencyKind::DynamicArtifact {
                    if profile.image_auth_policy == ImageAuthPolicy::LocalOnly
                        && input.role == "build_destination"
                    {
                        (
                            "WARN".to_string(),
                            "环境处于 local_only 策略，构建产物不会自动推送至远端私有仓库"
                                .to_string(),
                        )
                    } else if input.role == "build_destination"
                        && matches!(resolved.auth, ResolvedAuth::Anonymous)
                    {
                        (
                            "WARN".to_string(),
                            "构建产物未匹配到推送仓库凭证，目标仓库需允许匿名推送或补充凭证"
                                .to_string(),
                        )
                    } else {
                        (
                            "OK".to_string(),
                            "动态构建产物（无需预先存在于仓库，已完成目标仓库与凭证解析）"
                                .to_string(),
                        )
                    }
                } else if resolved.effective_pull_policy == ImagePullPolicy::Never {
                    (
                        "WARN".to_string(),
                        "离线策略（never/local_only）：构建前需确保目标宿主机已缓存或手工导入该镜像"
                            .to_string(),
                    )
                } else if resolved.mirror_applied {
                    (
                        "OK".to_string(),
                        format!(
                            "已按环境 Mirror 重写为 {}，可通过环境预检/预拉取确认",
                            resolved.effective_image
                        ),
                    )
                } else {
                    (
                        "OK".to_string(),
                        "静态依赖镜像已按环境策略完成解析，可通过环境预检或预拉取就绪"
                            .to_string(),
                    )
                };

                out.push(PipelineImageAnalysisItem {
                    step_name: input.step_name.clone(),
                    step_type: input.step_type.clone(),
                    role: input.role.clone(),
                    dependency_kind,
                    original_image: resolved.original_image,
                    resolved_image: resolved.effective_image,
                    registry_host: reg_host,
                    credential_name: cred_name,
                    auth_source: Some(auth_src),
                    pull_policy: pull_str,
                    status,
                    detail,
                });
            }
            Err(err) => {
                out.push(PipelineImageAnalysisItem {
                    step_name: input.step_name.clone(),
                    step_type: input.step_type.clone(),
                    role: input.role.clone(),
                    dependency_kind,
                    original_image: effective_raw.clone(),
                    resolved_image: effective_raw.clone(),
                    registry_host: extract_static_host_hint(&effective_raw),
                    credential_name: explicit_arg.map(|(c, _)| c.to_string()),
                    auth_source: None,
                    pull_policy: input
                        .pull_policy
                        .as_deref()
                        .unwrap_or(profile.pull_policy.as_str())
                        .to_string(),
                    status: "BLOCKED".to_string(),
                    detail: err,
                });
            }
        }
    }
    out
}

/// 按目标机架构与容器运行时适配器生成批量离线迁移脚本（返回 `(export_script, import_script)`）
pub fn build_offline_migration_script(
    images: &[String],
    target_platform: Option<&str>,
    runtime_adapter: Option<&str>,
) -> (String, String) {
    let mut unique: Vec<String> = Vec::new();
    for raw in images {
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && !trimmed.contains("${")
            && !unique.iter().any(|u| u == trimmed)
        {
            unique.push(trimmed.to_string());
        }
    }

    let platform = target_platform
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("linux/amd64");
    let runtime_cmd = match runtime_adapter.map(str::trim).unwrap_or("") {
        "ssh_cli_podman" => "podman",
        "ssh_cli_sudo_podman" => "sudo -n podman",
        "ssh_cli_sudo_docker" => "sudo -n docker",
        _ => "docker",
    };

    if unique.is_empty() {
        let export_empty = "# 当前环境关联的流水线暂无需要离线迁移的静态镜像\n".to_string();
        let import_empty = format!(
            "# 当前无待导入静态镜像；如有离线 tar 包可执行：\n# {runtime_cmd} load -i sunmao-offline-images.tar\n"
        );
        return (export_empty, import_empty);
    }

    let mut array_lines = String::new();
    for img in &unique {
        array_lines.push_str("  ");
        array_lines.push_str(&posix_quote_arg(img));
        array_lines.push('\n');
    }

    let quoted_platform = posix_quote_arg(platform);
    let export_script = format!(
        "#!/usr/bin/env bash\nset -euo pipefail\nPLATFORM={quoted_platform}\nOUT_TAR=\"sunmao-offline-images.tar\"\nIMAGES=(\n{array_lines})\nfor img in \"${{IMAGES[@]}}\"; do\n  echo \"[export] pulling --platform ${{PLATFORM}} ${{img}}\"\n  docker pull --platform \"${{PLATFORM}}\" \"${{img}}\"\ndone\necho \"[export] saving ${{#IMAGES[@]}} image(s) -> ${{OUT_TAR}}\"\ndocker save -o \"${{OUT_TAR}}\" \"${{IMAGES[@]}}\"\n"
    );

    let import_script = format!(
        "#!/usr/bin/env bash\nset -euo pipefail\nIN_TAR=\"${{1:-sunmao-offline-images.tar}}\"\necho \"[import] loading offline images from ${{IN_TAR}}\"\n{runtime_cmd} load -i \"${{IN_TAR}}\"\n"
    );

    (export_script, import_script)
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

    #[test]
    fn analyze_pipeline_images_separates_static_and_dynamic_and_applies_slots() {
        let mut profile = ImageProfilePlan {
            image_auth_policy: ImageAuthPolicy::Explicit,
            pull_policy: ImagePullPolicy::IfNotPresent,
            git_clone_image: Some("harbor.corp/ci/git:2.45".into()),
            default_runtime_image: Some("harbor.corp/base/alpine:3.20".into()),
            ..Default::default()
        };
        profile
            .registry_mirrors
            .insert("docker.io".into(), "harbor.corp/dockerhub-proxy".into());

        let bindings = vec![binding("b1", "harbor-ci", "harbor.corp", "ci", 10, false),
            binding("b2", "harbor-prod", "harbor.corp", "", 100, true)];

        let inputs = vec![
            PipelineImageInput {
                step_name: "shell-default".into(),
                step_type: "shell".into(),
                role: "runtime".into(),
                raw_image: "alpine:3.19".into(),
                is_default_slot: true,
                explicit_credential: None,
                explicit_credential_host: None,
                pull_policy: None,
                is_build_artifact: false,
            },
            PipelineImageInput {
                step_name: "build-app".into(),
                step_type: "kaniko_build".into(),
                role: "tool_git".into(),
                raw_image: "alpine/git:latest".into(),
                is_default_slot: true,
                explicit_credential: None,
                explicit_credential_host: None,
                pull_policy: None,
                is_build_artifact: false,
            },
            PipelineImageInput {
                step_name: "build-app".into(),
                step_type: "kaniko_build".into(),
                role: "build_destination".into(),
                raw_image: "harbor.corp/apps/api:${COMMIT_SHA_SHORT}".into(),
                is_default_slot: false,
                explicit_credential: None,
                explicit_credential_host: None,
                pull_policy: None,
                is_build_artifact: true,
            },
            PipelineImageInput {
                step_name: "deploy-app".into(),
                step_type: "deploy".into(),
                role: "deploy".into(),
                raw_image: "harbor.corp/apps/api:v1".into(),
                is_default_slot: false,
                explicit_credential: None,
                explicit_credential_host: None,
                pull_policy: None,
                is_build_artifact: true,
            },
            PipelineImageInput {
                step_name: "public-tool".into(),
                step_type: "container_deploy".into(),
                role: "deploy".into(),
                raw_image: "ghcr.io/foo/bar:1".into(),
                is_default_slot: false,
                explicit_credential: None,
                explicit_credential_host: None,
                pull_policy: None,
                is_build_artifact: false,
            },
        ];

        let items = analyze_pipeline_images(&inputs, &profile, &bindings, false);
        assert_eq!(items.len(), 5);
        assert_eq!(items[0].resolved_image, "harbor.corp/base/alpine:3.20");
        assert_eq!(items[0].dependency_kind, ImageDependencyKind::StaticDependency);
        assert_eq!(items[0].credential_name.as_deref(), Some("harbor-prod"));
        assert_eq!(items[0].status, "OK");

        assert_eq!(items[1].resolved_image, "harbor.corp/ci/git:2.45");
        assert_eq!(items[1].credential_name.as_deref(), Some("harbor-ci"));

        assert_eq!(items[2].dependency_kind, ImageDependencyKind::DynamicArtifact);
        assert_eq!(items[2].status, "OK");
        assert_eq!(items[2].credential_name.as_deref(), Some("harbor-prod"));

        assert_eq!(items[3].dependency_kind, ImageDependencyKind::DynamicArtifact);
        assert_eq!(items[3].status, "OK");

        // Unbound ghcr.io static dependency in explicit mode must be BLOCKED
        assert_eq!(items[4].status, "BLOCKED");
    }

    #[test]
    fn offline_migration_script_respects_platform_and_podman_sudo() {
        let imgs = vec![
            "harbor.corp/base/alpine:3.20".to_string(),
            "harbor.corp/ci/git:2.45".to_string(),
            "harbor.corp/base/alpine:3.20".to_string(),
            "harbor.corp/apps/api:${TAG}".to_string(),
        ];
        let (exp, imp) =
            build_offline_migration_script(&imgs, Some("linux/arm64"), Some("ssh_cli_sudo_podman"));
        assert!(exp.contains("PLATFORM='linux/arm64'"), "{exp}");
        assert!(exp.contains("'harbor.corp/base/alpine:3.20'"), "{exp}");
        assert!(exp.contains("docker save -o \"${OUT_TAR}\""), "{exp}");
        assert!(!exp.contains("${TAG}"), "dynamic ref should be excluded: {exp}");
        assert!(imp.contains("sudo -n podman load -i"), "{imp}");
    }

    #[test]
    fn analyze_pipeline_images_host_warns_only_explicit_shell_image() {
        let inputs = vec![
            PipelineImageInput {
                step_name: "explicit-shell".into(),
                step_type: "shell".into(),
                role: "runtime".into(),
                raw_image: "golang:1.22".into(),
                is_default_slot: false,
                explicit_credential: None,
                explicit_credential_host: None,
                pull_policy: None,
                is_build_artifact: false,
            },
            PipelineImageInput {
                step_name: "default-shell".into(),
                step_type: "shell".into(),
                role: "runtime".into(),
                raw_image: "alpine:3.19".into(),
                is_default_slot: true,
                explicit_credential: None,
                explicit_credential_host: None,
                pull_policy: None,
                is_build_artifact: false,
            },
            PipelineImageInput {
                step_name: "build-img".into(),
                step_type: "kaniko_build".into(),
                role: "tool_kaniko".into(),
                raw_image: "gcr.io/kaniko-project/executor:v1.23.2".into(),
                is_default_slot: true,
                explicit_credential: None,
                explicit_credential_host: None,
                pull_policy: None,
                is_build_artifact: false,
            },
        ];

        let items = analyze_pipeline_images(&inputs, &ImageProfilePlan::default(), &[], true);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].status, "WARN");
        assert!(items[0].detail.contains("golang:1.22"));
        assert_eq!(items[1].status, "SKIPPED");
        assert_eq!(items[2].status, "SKIPPED");
    }
}
