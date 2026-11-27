//! Nacos 3 对接模块（配置中心 + 服务注册）
//!
//! 兼容 Nacos 3.x OpenAPI v3 登录（`/nacos/v3/auth/user/login`）与 Nacos 1/2
//! 传统登录（`/nacos/v1/auth/login`），并通过 gRPC 维持配置监听与服务实例心跳。

use nacos_sdk::api::config::{
    ConfigChangeListener, ConfigResponse, ConfigService, ConfigServiceBuilder,
};
use nacos_sdk::api::naming::{NamingService, NamingServiceBuilder, ServiceInstance};
use nacos_sdk::api::plugin::{AuthContext, AuthPlugin, LoginIdentityContext, RequestResource};
use nacos_sdk::api::props::{CacheKind, ClientProps};
use serde::Deserialize;
use std::collections::HashMap;
use std::net::UdpSocket;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use sunmao_shared::config::NacosConfig;
use tracing::{debug, error, info, warn};

/// Nacos 3 + Nacos 1/2 双协议兼容 HTTP 登录鉴权插件
struct NacosAuthPlugin {
    username: String,
    password: String,
    http: reqwest::Client,
    state: RwLock<AuthTokenState>,
}

struct AuthTokenState {
    identity: LoginIdentityContext,
    next_refresh: Instant,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoginTokenPayload {
    access_token: String,
    #[serde(default = "default_token_ttl")]
    token_ttl: u64,
}

#[derive(Debug, Deserialize)]
struct V3ApiWrapper<T> {
    #[serde(default)]
    code: i32,
    data: Option<T>,
}

fn default_token_ttl() -> u64 {
    18000
}

impl NacosAuthPlugin {
    fn new(username: String, password: String) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            username,
            password,
            http,
            state: RwLock::new(AuthTokenState {
                identity: LoginIdentityContext::default(),
                next_refresh: Instant::now(),
            }),
        }
    }

    /// 解析 Nacos 登录响应：兼容直接返回 `{accessToken, tokenTtl}` 与 v3 `{code: 0, data: {...}}`
    pub(crate) fn parse_login_payload(body: &str) -> Option<LoginTokenPayload> {
        if let Ok(direct) = serde_json::from_str::<LoginTokenPayload>(body) {
            if !direct.access_token.is_empty() {
                return Some(direct);
            }
        }
        if let Ok(wrapped) = serde_json::from_str::<V3ApiWrapper<LoginTokenPayload>>(body) {
            if wrapped.code == 0 {
                if let Some(data) = wrapped.data {
                    if !data.access_token.is_empty() {
                        return Some(data);
                    }
                }
            }
        }
        None
    }

    async fn try_login_endpoint(&self, url: &str) -> Result<Option<LoginTokenPayload>, String> {
        let resp = self
            .http
            .post(url)
            .form(&[
                ("username", self.username.as_str()),
                ("password", self.password.as_str()),
            ])
            .send()
            .await
            .map_err(|e| format!("request failed: {}", e))?;

        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| format!("read response failed: {}", e))?;

        if !status.is_success() {
            return Err(format!("HTTP {} body={}", status, text));
        }

        match Self::parse_login_payload(&text) {
            Some(payload) => Ok(Some(payload)),
            None => Err(format!("unexpected login payload: {}", text)),
        }
    }
}

#[async_trait::async_trait]
impl AuthPlugin for NacosAuthPlugin {
    async fn login(&self, server_list: Arc<Vec<String>>, _auth_context: Arc<AuthContext>) {
        if self.username.trim().is_empty() || self.password.trim().is_empty() {
            return;
        }
        {
            let guard = self.state.read().expect("nacos auth state lock");
            if Instant::now() < guard.next_refresh {
                return;
            }
        }

        let Some(server_addr) = server_list.first() else {
            return;
        };
        let base = if server_addr.starts_with("http://") || server_addr.starts_with("https://") {
            server_addr.trim_end_matches('/').to_string()
        } else {
            format!("http://{}", server_addr.trim_end_matches('/'))
        };

        let v3_url = format!("{}/nacos/v3/auth/user/login", base);
        let v1_url = format!("{}/nacos/v1/auth/login", base);

        let payload = match self.try_login_endpoint(&v3_url).await {
            Ok(Some(p)) => Some(p),
            Ok(None) => None,
            Err(v3_err) => {
                debug!("Nacos v3 login fallback to v1 ({})", v3_err);
                match self.try_login_endpoint(&v1_url).await {
                    Ok(p) => p,
                    Err(v1_err) => {
                        error!(
                            v3_error = %v3_err,
                            v1_error = %v1_err,
                            "Nacos login failed on both v3 and v1 endpoints"
                        );
                        None
                    }
                }
            }
        };

        if let Some(payload) = payload {
            let refresh_secs = (payload.token_ttl / 2).max(30);
            let identity =
                LoginIdentityContext::default().add_context("accessToken", payload.access_token);
            let mut guard = self.state.write().expect("nacos auth state lock");
            guard.identity = identity;
            guard.next_refresh = Instant::now() + Duration::from_secs(refresh_secs);
            debug!(refresh_in_secs = refresh_secs, "Nacos accessToken refreshed");
        }
    }

    fn get_login_identity(&self, _: RequestResource) -> LoginIdentityContext {
        self.state
            .read()
            .expect("nacos auth state lock")
            .identity
            .clone()
    }
}

/// 配置变更回调类型：(content, data_id, md5)
pub type ConfigChangeCallback = Arc<dyn Fn(&str, &str, &str) + Send + Sync>;

struct HotReloadConfigListener {
    on_change: ConfigChangeCallback,
}

impl ConfigChangeListener for HotReloadConfigListener {
    fn notify(&self, config_resp: ConfigResponse) {
        info!(
            namespace = %config_resp.namespace(),
            group = %config_resp.group(),
            data_id = %config_resp.data_id(),
            md5 = %config_resp.md5(),
            "Received Nacos configuration change notification"
        );
        (self.on_change)(
            config_resp.content(),
            config_resp.data_id(),
            config_resp.md5(),
        );
    }
}

/// Nacos 运行时句柄（保持连接与优雅下线）
pub struct NacosRuntime {
    _config_service: Option<ConfigService>,
    naming_service: Option<NamingService>,
    service_name: String,
    group: String,
    instance: Option<ServiceInstance>,
}

impl NacosRuntime {
    /// 服务关闭时从 Nacos 注销实例
    pub async fn shutdown(self) {
        if let (Some(naming), Some(instance)) = (self.naming_service, self.instance) {
            let group = if self.group.trim().is_empty() {
                None
            } else {
                Some(self.group)
            };
            match naming
                .deregister_instance(self.service_name.clone(), group, instance.clone())
                .await
            {
                Ok(_) => info!(
                    service = %self.service_name,
                    ip = %instance.ip,
                    port = instance.port,
                    "Deregistered instance from Nacos"
                ),
                Err(e) => warn!(
                    service = %self.service_name,
                    error = %e,
                    "Failed to deregister instance from Nacos"
                ),
            }
        }
    }
}

fn build_client_props(cfg: &NacosConfig) -> ClientProps {
    let mut props = ClientProps::new()
        .server_addr(normalize_server_addr(&cfg.server_addr))
        .namespace(normalize_namespace(&cfg.namespace))
        .app_name(cfg.service_name.clone())
        .cache_kind(CacheKind::None)
        .env_first(false);

    if let Some(grpc_port) = cfg.grpc_port {
        props = props.remote_grpc_port(grpc_port);
    }
    if !cfg.username.trim().is_empty() {
        props = props.auth_username(cfg.username.clone());
    }
    if !cfg.password.trim().is_empty() {
        props = props.auth_password(cfg.password.clone());
    }
    props
}

fn build_auth_plugin(cfg: &NacosConfig) -> Option<Arc<dyn nacos_sdk::api::plugin::AuthPlugin>> {
    if cfg.username.trim().is_empty() || cfg.password.trim().is_empty() {
        None
    } else {
        Some(Arc::new(NacosAuthPlugin::new(
            cfg.username.clone(),
            cfg.password.clone(),
        )))
    }
}

fn normalize_server_addr(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_end_matches('/');
    if trimmed.contains(':') {
        trimmed.to_string()
    } else {
        format!("{}:8848", trimmed)
    }
}

fn normalize_namespace(ns: &str) -> String {
    let trimmed = ns.trim();
    if trimmed.eq_ignore_ascii_case("public") {
        String::new()
    } else {
        trimmed.to_string()
    }
}

/// 从 Nacos 配置中心拉取初始配置（返回 ConfigService、配置原文与 md5）
pub async fn init_config_center(
    cfg: &NacosConfig,
) -> anyhow::Result<Option<(ConfigService, String, String)>> {
    if !cfg.enabled || !cfg.config_enabled {
        return Ok(None);
    }

    let props = build_client_props(cfg);
    let mut builder = ConfigServiceBuilder::new(props);
    if let Some(plugin) = build_auth_plugin(cfg) {
        builder = builder.with_auth_plugin(plugin);
    }

    let config_service = builder.build().await?;
    let resp = config_service
        .get_config(cfg.data_id.clone(), cfg.group.clone())
        .await?;

    let content = resp.content().to_string();
    let md5 = resp.md5().to_string();
    info!(
        namespace = %cfg.namespace,
        group = %cfg.group,
        data_id = %cfg.data_id,
        md5 = %md5,
        "Fetched configuration from Nacos"
    );

    Ok(Some((config_service, content, md5)))
}

/// 绑定运行期配置热更新监听器
pub async fn attach_config_listener(
    config_service: &ConfigService,
    cfg: &NacosConfig,
    on_change: ConfigChangeCallback,
) -> anyhow::Result<()> {
    config_service
        .add_listener(
            cfg.data_id.clone(),
            cfg.group.clone(),
            Arc::new(HotReloadConfigListener { on_change }),
        )
        .await?;
    info!(
        namespace = %cfg.namespace,
        group = %cfg.group,
        data_id = %cfg.data_id,
        "Attached Nacos hot-reload config listener"
    );
    Ok(())
}

/// 仅保持 ConfigService 存活（用于启用配置中心但关闭服务注册的场景）
pub fn runtime_config_only(cfg: &NacosConfig, config_service: ConfigService) -> NacosRuntime {
    NacosRuntime {
        _config_service: Some(config_service),
        naming_service: None,
        service_name: cfg.service_name.clone(),
        group: cfg.group.clone(),
        instance: None,
    }
}

/// 注册 `sunmao-server` 实例到 Nacos 服务发现
pub async fn init_service_registration(
    cfg: &NacosConfig,
    config_service: Option<ConfigService>,
    port: u16,
) -> anyhow::Result<NacosRuntime> {
    if !cfg.enabled || !cfg.register_enabled {
        return Ok(NacosRuntime {
            _config_service: config_service,
            naming_service: None,
            service_name: cfg.service_name.clone(),
            group: cfg.group.clone(),
            instance: None,
        });
    }

    let props = build_client_props(cfg);
    let mut builder = NamingServiceBuilder::new(props);
    if let Some(plugin) = build_auth_plugin(cfg) {
        builder = builder.with_auth_plugin(plugin);
    }

    let naming_service = builder.build().await?;
    let ip = resolve_advertise_ip();
    let mut metadata = HashMap::new();
    metadata.insert("version".to_string(), env!("CARGO_PKG_VERSION").to_string());

    let instance = ServiceInstance {
        ip: ip.clone(),
        port: port as i32,
        weight: 1.0,
        healthy: true,
        enabled: true,
        ephemeral: true,
        metadata,
        ..Default::default()
    };

    let group = if cfg.group.trim().is_empty() {
        None
    } else {
        Some(cfg.group.clone())
    };

    naming_service
        .register_instance(cfg.service_name.clone(), group, instance.clone())
        .await?;

    info!(
        service = %cfg.service_name,
        namespace = %cfg.namespace,
        group = %cfg.group,
        ip = %ip,
        port = port,
        "Registered service instance in Nacos"
    );

    Ok(NacosRuntime {
        _config_service: config_service,
        naming_service: Some(naming_service),
        service_name: cfg.service_name.clone(),
        group: cfg.group.clone(),
        instance: Some(instance),
    })
}

fn resolve_advertise_ip() -> String {
    for key in ["SUNMAO_REGISTER_IP", "POD_IP"] {
        if let Ok(ip) = std::env::var(key) {
            if !ip.trim().is_empty() {
                return ip.trim().to_string();
            }
        }
    }
    if let Ok(socket) = UdpSocket::bind("0.0.0.0:0") {
        if socket.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = socket.local_addr() {
                return addr.ip().to_string();
            }
        }
    }
    "127.0.0.1".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_server_addr() {
        assert_eq!(
            normalize_server_addr("infra-core-nacos-headless.infra.svc.cluster.local"),
            "infra-core-nacos-headless.infra.svc.cluster.local:8848"
        );
        assert_eq!(
            normalize_server_addr("http://nacos.local:18848/"),
            "nacos.local:18848"
        );
    }

    #[test]
    fn test_normalize_namespace() {
        assert_eq!(normalize_namespace("public"), "");
        assert_eq!(normalize_namespace("sunmao"), "sunmao");
    }

    #[test]
    fn test_parse_login_payload_v1_and_v3() {
        let v1 = r#"{"accessToken":"tok-v1","tokenTtl":18000}"#;
        let parsed_v1 = NacosAuthPlugin::parse_login_payload(v1).unwrap();
        assert_eq!(parsed_v1.access_token, "tok-v1");
        assert_eq!(parsed_v1.token_ttl, 18000);

        let v3 = r#"{"code":0,"message":"success","data":{"accessToken":"tok-v3","tokenTtl":7200}}"#;
        let parsed_v3 = NacosAuthPlugin::parse_login_payload(v3).unwrap();
        assert_eq!(parsed_v3.access_token, "tok-v3");
        assert_eq!(parsed_v3.token_ttl, 7200);
    }
}
