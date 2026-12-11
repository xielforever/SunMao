//! 跨节点与跨集群共享工作区抽象（`WorkspaceBackend`）
//!
//! 统一支持：
//! - `local_hostpath`：控制面本地目录 + `nodeName` 亲和（默认）；
//! - `object_store`：S3 / MinIO 对象存储中转（跨集群零网络存储耦合）；
//! - `kube_pvc`：Kubernetes RWX PVC 共享（`dynamic_per_build` 与 `shared_static`）。

pub mod s3_sigv4;

use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;

pub use s3_sigv4::{S3Client, S3ClientConfig};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum WorkspaceMode {
    #[default]
    LocalHostPath,
    ObjectStore(ObjectStoreWorkspaceConfig),
    KubePvc(KubePvcWorkspaceConfig),
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ObjectStoreWorkspaceConfig {
    #[serde(default)]
    pub endpoint: String,
    #[serde(default = "default_s3_region")]
    pub region: String,
    #[serde(default)]
    pub bucket: String,
    #[serde(default = "default_s3_prefix")]
    pub prefix: String,
    #[serde(default)]
    pub credential_id: Option<Uuid>,
    #[serde(default = "default_true_bool")]
    pub force_path_style: bool,
    #[serde(default = "default_true_bool")]
    pub tls_verify: bool,
    #[serde(default)]
    pub ca_cert: String,
    #[serde(default = "default_sync_image")]
    pub sync_image: String,
    #[serde(default = "default_retain_hours")]
    pub retain_on_failure_hours: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct KubePvcWorkspaceConfig {
    #[serde(default = "default_pvc_mode")]
    pub pvc_mode: String,
    #[serde(default)]
    pub storage_class: String,
    #[serde(default = "default_access_mode")]
    pub access_mode: String,
    #[serde(default = "default_pvc_size")]
    pub size: String,
    #[serde(default)]
    pub existing_pvc_name: String,
    #[serde(default = "default_sub_path_prefix")]
    pub sub_path_prefix: String,
    #[serde(default = "default_retain_hours")]
    pub retain_on_failure_hours: u64,
}

fn default_s3_region() -> String {
    "us-east-1".to_string()
}

fn default_s3_prefix() -> String {
    "builds/".to_string()
}

fn default_true_bool() -> bool {
    true
}

fn default_sync_image() -> String {
    "alpine:3.19".to_string()
}

fn default_retain_hours() -> u64 {
    0
}

fn default_pvc_mode() -> String {
    "dynamic_per_build".to_string()
}

fn default_access_mode() -> String {
    "ReadWriteMany".to_string()
}

fn default_pvc_size() -> String {
    "10Gi".to_string()
}

fn default_sub_path_prefix() -> String {
    "sunmao-builds".to_string()
}

/// K8s Pod 工作区挂载计划
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KubeWorkspaceMount {
    HostPath {
        host_path: String,
        node_name: Option<String>,
    },
    Pvc {
        claim_name: String,
        sub_path: Option<String>,
    },
    ObjectStoreInit {
        presigned_url: String,
        sync_image: String,
        tls_verify: bool,
        ca_cert: Option<String>,
        secret_name: String,
    },
}

pub fn parse_workspace_mode(
    mode: &str,
    config: &serde_json::Value,
) -> Result<WorkspaceMode, String> {
    match mode.trim().to_ascii_lowercase().as_str() {
        "" | "local_hostpath" => Ok(WorkspaceMode::LocalHostPath),
        "object_store" => {
            let parsed: ObjectStoreWorkspaceConfig = serde_json::from_value(config.clone())
                .map_err(|e| format!("invalid object_store workspace_config: {e}"))?;
            Ok(WorkspaceMode::ObjectStore(parsed))
        }
        "kube_pvc" => {
            let parsed: KubePvcWorkspaceConfig = serde_json::from_value(config.clone())
                .map_err(|e| format!("invalid kube_pvc workspace_config: {e}"))?;
            Ok(WorkspaceMode::KubePvc(parsed))
        }
        other => Err(format!(
            "unknown workspace_mode '{other}': must be local_hostpath, object_store or kube_pvc"
        )),
    }
}

/// 纯 Rust 将目录打包为标准 POSIX `ustar` `.tar` 字节流（跳过 `.git` 大对象可选保留或全量打包，无需外部 tar 工具）
pub fn pack_directory_tar(root: &Path) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    if !root.exists() {
        out.extend_from_slice(&[0u8; 1024]);
        return Ok(out);
    }
    append_dir_recursive(root, root, &mut out)?;
    // EOF: two 512-byte zero blocks
    out.extend_from_slice(&[0u8; 1024]);
    Ok(out)
}

fn append_dir_recursive(base: &Path, current: &Path, out: &mut Vec<u8>) -> anyhow::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(current)?
        .filter_map(|e| e.ok())
        .collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let path = entry.path();
        let rel = path.strip_prefix(base)?;
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if rel_str.is_empty() {
            continue;
        }
        let meta = entry.metadata()?;
        if meta.is_dir() {
            let dir_name = if rel_str.ends_with('/') {
                rel_str
            } else {
                format!("{rel_str}/")
            };
            write_tar_header(out, &dir_name, 0o755, 0, b'5');
            append_dir_recursive(base, &path, out)?;
        } else if meta.is_file() {
            let data = std::fs::read(&path)?;
            #[cfg(unix)]
            let mode = {
                use std::os::unix::fs::PermissionsExt;
                meta.permissions().mode() & 0o777
            };
            #[cfg(not(unix))]
            let mode = 0o644u32;

            write_tar_header(out, &rel_str, mode, data.len() as u64, b'0');
            out.extend_from_slice(&data);
            let rem = data.len() % 512;
            if rem != 0 {
                out.resize(out.len() + (512 - rem), 0);
            }
        }
    }
    Ok(())
}

fn write_tar_header(out: &mut Vec<u8>, name: &str, mode: u32, size: u64, typeflag: u8) {
    let mut hdr = [0u8; 512];
    let name_bytes = name.as_bytes();
    if name_bytes.len() <= 100 {
        hdr[..name_bytes.len()].copy_from_slice(name_bytes);
    } else if let Some(split_pos) = name_bytes[..name_bytes.len().min(255)]
        .iter()
        .rposition(|&b| b == b'/')
    {
        let (prefix, short_name) = (&name_bytes[..split_pos], &name_bytes[split_pos + 1..]);
        let nlen = short_name.len().min(100);
        let plen = prefix.len().min(155);
        hdr[..nlen].copy_from_slice(&short_name[..nlen]);
        hdr[345..345 + plen].copy_from_slice(&prefix[..plen]);
    } else {
        hdr[..100].copy_from_slice(&name_bytes[..100]);
    }

    write_octal(&mut hdr[100..108], mode as u64, 7);
    write_octal(&mut hdr[108..116], 0, 7);
    write_octal(&mut hdr[116..124], 0, 7);
    write_octal(&mut hdr[124..136], size, 11);
    write_octal(&mut hdr[136..148], 0, 11);
    hdr[148..156].fill(b' ');
    hdr[156] = typeflag;
    hdr[257..263].copy_from_slice(b"ustar\0");
    hdr[263..265].copy_from_slice(b"00");

    let csum: u32 = hdr.iter().map(|&b| b as u32).sum();
    let csum_str = format!("{csum:06o}\0 ");
    hdr[148..156].copy_from_slice(csum_str.as_bytes());
    out.extend_from_slice(&hdr);
}

fn write_octal(slot: &mut [u8], val: u64, digits: usize) {
    let formatted = format!("{val:0width$o}", width = digits);
    let bytes = formatted.as_bytes();
    let copy_len = bytes.len().min(slot.len().saturating_sub(1));
    slot[..copy_len].copy_from_slice(&bytes[bytes.len() - copy_len..]);
}

/// 生成工作区打包对象 Key
pub fn build_workspace_object_key(prefix: &str, build_id: Uuid) -> String {
    let clean = prefix.trim().trim_matches('/');
    if clean.is_empty() {
        format!("{build_id}/workspace.tar")
    } else {
        format!("{clean}/{build_id}/workspace.tar")
    }
}
