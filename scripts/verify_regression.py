#!/usr/bin/env python3
"""
SunMao 全量自动化回归验收脚本（覆盖本地基线 + #40/#41/#43/#44 + Milestone #11 CA1–CA4 / #48）

支持阶段（--stage，可重复或逗号分隔）：
  local   检查 migrations/0010+ LF 换行、脚本依赖；配合 --with-local-builds 运行 cargo test 与前端构建
  health  校验 /healthz、/readyz 返回 200，且未鉴权访问 /api/auth/me 与 /api/users 返回 401
  i40     (#40) 校验 /api/stats、项目列表与管道列表 last_build 契约
  i41     (#41) 校验 /api/pipelines/validate（含 bool 参数与 git_clone）及构建历史分页接口
  i43     (#43) 校验用户管理列表、非管理员全局 403 拦截与项目级权限矩阵（含 try/finally 全清理）
  i44     (#44) 校验执行环境 capabilities、列表契约及 SSH 缺凭证 400 校验
  ca1     (#58) 复用 verify_runtime_adaptive.verify_ca1
  ca2     (#59) 复用 verify_runtime_adaptive.verify_ca2
  ca3     (#60/#48) 复用 verify_runtime_adaptive.verify_ca3（需传 --env-name，否则标 SKIP）
  ca4     (#61) 校验前端静态资源包同时覆盖 CA4 与 #40/#43/#44 契约标记
  all     顺序执行以上全部阶段（默认）

鉴权（零硬编码密码）：
  优先读取环境变量 SUNMAO_TOKEN，或读取 SUNMAO_USERNAME（默认 admin）+ SUNMAO_PASSWORD。
  未提供凭证且未传 --require-auth 时，需鉴权阶段自动标 SKIP 而不误报 FAIL。
"""

import argparse
import json
import os
import re
import secrets
import shutil
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

SCRIPT_DIR = Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import verify_runtime_adaptive as vra  # noqa: E402

CheckFailure = vra.CheckFailure
http_req = vra.http_req
wait_http_200 = vra.wait_http_200

ALL_STAGES = ("local", "health", "i40", "i41", "i43", "i44", "ca1", "ca2", "ca3", "ca4")
AUTH_REQUIRED_STAGES = {"i40", "i41", "i43", "i44", "ca1", "ca2", "ca3"}


def try_resolve_token(base_url: str, require_auth: bool) -> Tuple[Optional[str], Optional[str]]:
    env_tok = os.environ.get("SUNMAO_TOKEN", "").strip()
    if env_tok:
        return env_tok, None

    username = os.environ.get("SUNMAO_USERNAME", "admin").strip() or "admin"
    password = os.environ.get("SUNMAO_PASSWORD", "")
    if not password:
        msg = "未设置环境变量 SUNMAO_TOKEN 或 SUNMAO_PASSWORD"
        if require_auth:
            raise CheckFailure(f"{msg}（已开启 --require-auth）")
        return None, msg

    st, raw = http_req(
        base_url,
        "/api/auth/login",
        method="POST",
        data={"username": username, "password": password},
    )
    if st != 200:
        raise CheckFailure(f"登录失败 status={st}: {raw[:300]}")
    tok = json.loads(raw).get("token", "")
    if not tok:
        raise CheckFailure("登录响应缺少 token")
    return tok, None


def verify_local(repo_root: Path, with_local_builds: bool) -> str:
    mig_dir = repo_root / "migrations"
    if not mig_dir.is_dir():
        raise CheckFailure(f"缺少迁移目录: {mig_dir}")

    sql_files = sorted(mig_dir.glob("*.sql"))
    if not sql_files:
        raise CheckFailure("migrations 目录为空")

    modern_crlf: List[str] = []
    legacy_crlf: List[str] = []
    for path in sql_files:
        if b"\r" in path.read_bytes():
            if path.name >= "0010_":
                modern_crlf.append(path.name)
            else:
                legacy_crlf.append(path.name)

    if modern_crlf:
        raise CheckFailure(f"以下现代迁移脚本含 CRLF (\\r): {', '.join(modern_crlf)}")

    notes: List[str] = [f"migrations 0010+ LF OK ({len(sql_files)} total, {len(legacy_crlf)} legacy 0001-0009 CRLF)"]

    if with_local_builds:
        cargo_res = subprocess.run(
            ["cargo", "test", "--workspace", "-j", "1"],
            cwd=str(repo_root),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        if cargo_res.returncode != 0:
            tail = (cargo_res.stdout + "\n" + cargo_res.stderr)[-800:]
            raise CheckFailure(f"cargo test --workspace -j 1 失败 (exit {cargo_res.returncode}):\n{tail}")
        notes.append("cargo test --workspace -j 1 PASS")

        npm_bin = shutil.which("npm.cmd") or shutil.which("npm")
        if not npm_bin:
            raise CheckFailure("未找到 npm / npm.cmd")
        fe_res = subprocess.run(
            [npm_bin, "--prefix", "frontend", "run", "build"],
            cwd=str(repo_root),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        if fe_res.returncode != 0:
            tail = (fe_res.stdout + "\n" + fe_res.stderr)[-800:]
            raise CheckFailure(f"npm --prefix frontend run build 失败 (exit {fe_res.returncode}):\n{tail}")
        notes.append("frontend build PASS")

    return "; ".join(notes)


def verify_health(base_url: str) -> str:
    wait_http_200(base_url, "/healthz")
    st_rz, rz_body = http_req(base_url, "/readyz")
    if st_rz != 200:
        raise CheckFailure(f"/readyz 未就绪 status={st_rz}: {rz_body[:200]}")

    for path in ("/api/auth/me", "/api/users"):
        st, body = http_req(base_url, path)
        if st != 401:
            raise CheckFailure(f"未携带凭证请求 {path} 期望 401，实际 {st}: {body[:200]}")

    return "/healthz=200, /readyz=200, unauthenticated /api/* returns 401"


def verify_i40(base_url: str, token: str) -> str:
    st_stats, raw_stats = http_req(base_url, "/api/stats", token=token)
    if st_stats != 200:
        raise CheckFailure(f"GET /api/stats 失败 status={st_stats}: {raw_stats[:200]}")

    st_proj, raw_proj = http_req(base_url, "/api/projects?page=1&page_size=20", token=token)
    if st_proj != 200:
        raise CheckFailure(f"GET /api/projects 失败 status={st_proj}: {raw_proj[:200]}")
    proj_data = json.loads(raw_proj)
    items = proj_data.get("items")
    if not isinstance(items, list) or "total" not in proj_data:
        raise CheckFailure(f"/api/projects 响应缺少 items/total: {raw_proj[:200]}")

    checked_pipelines = 0
    last_build_seen = 0
    for proj in items[:3]:
        pid = proj["id"]
        st_pipe, raw_pipe = http_req(base_url, f"/api/projects/{pid}/pipelines?page=1&page_size=20", token=token)
        if st_pipe != 200:
            raise CheckFailure(f"GET /api/projects/{pid}/pipelines 失败 status={st_pipe}: {raw_pipe[:200]}")
        pipe_data = json.loads(raw_pipe)
        pipes = pipe_data.get("items")
        if not isinstance(pipes, list):
            raise CheckFailure(f"管道列表缺少 items: {raw_pipe[:200]}")
        checked_pipelines += len(pipes)
        for p in pipes:
            lb = p.get("last_build")
            if lb is not None:
                for key in ("id", "number", "status"):
                    if key not in lb:
                        raise CheckFailure(f"管道 {p.get('name')} 的 last_build 缺少字段 '{key}': {lb}")
                last_build_seen += 1

    return (
        f"/api/stats=200; {len(items)} projects, {checked_pipelines} pipelines checked, "
        f"{last_build_seen} with valid last_build"
    )


def verify_i41(base_url: str, token: str) -> str:
    valid_yaml = """name: regression-validate-demo
params:
  - name: DEPLOY
    type: bool
    default: "true"
    required: false
env:
  APP_ENV: staging
steps:
  - type: git_clone
    name: clone
    url: https://github.com/xielforever/SunMao.git
    branch: main
  - type: shell
    name: echo-ok
    script: echo ok
"""
    st_ok, raw_ok = http_req(
        base_url,
        "/api/pipelines/validate",
        method="POST",
        token=token,
        data={"definition_yaml": valid_yaml},
    )
    if st_ok != 200 or not json.loads(raw_ok).get("ok"):
        raise CheckFailure(f"合法 YAML /api/pipelines/validate 校验失败 status={st_ok}: {raw_ok[:300]}")

    st_bad, raw_bad = http_req(
        base_url,
        "/api/pipelines/validate",
        method="POST",
        token=token,
        data={"definition_yaml": "name: bad-empty-steps\nsteps: []\n"},
    )
    if st_bad != 400:
        raise CheckFailure(f"空 steps YAML 期望 400，实际 {st_bad}: {raw_bad[:200]}")

    # Inspect build history pagination endpoint if any pipeline exists
    st_proj, raw_proj = http_req(base_url, "/api/projects?page=1&page_size=5", token=token)
    builds_checked = "no existing pipeline"
    if st_proj == 200:
        for proj in json.loads(raw_proj).get("items", []):
            st_pipe, raw_pipe = http_req(base_url, f"/api/projects/{proj['id']}/pipelines?page=1&page_size=5", token=token)
            if st_pipe == 200:
                pipes = json.loads(raw_pipe).get("items", [])
                if pipes:
                    pipe_id = pipes[0]["id"]
                    st_b, raw_b = http_req(base_url, f"/api/pipelines/{pipe_id}/builds?page=1&page_size=20", token=token)
                    if st_b != 200:
                        raise CheckFailure(f"GET /api/pipelines/{pipe_id}/builds 失败 status={st_b}: {raw_b[:200]}")
                    b_data = json.loads(raw_b)
                    if not isinstance(b_data.get("items"), list) or "total" not in b_data:
                        raise CheckFailure(f"构建历史响应缺少 items/total: {raw_b[:200]}")
                    builds_checked = f"builds={len(b_data['items'])}/total={b_data['total']}"
                    break

    return f"validate(valid=200, invalid=400); build history OK ({builds_checked})"


def verify_i43(base_url: str, token: str) -> Tuple[str, str]:
    st_me, raw_me = http_req(base_url, "/api/auth/me", token=token)
    if st_me != 200:
        raise CheckFailure(f"GET /api/auth/me 失败 status={st_me}: {raw_me[:200]}")
    me = json.loads(raw_me)
    if not me.get("is_admin"):
        return "SKIP", f"当前账号 '{me.get('username')}' 非管理员，跳过 RBAC 创建与权限矩阵闭环测试"

    st_users, raw_users = http_req(base_url, "/api/users", token=token)
    if st_users != 200 or not isinstance(json.loads(raw_users), list):
        raise CheckFailure(f"GET /api/users 失败 status={st_users}: {raw_users[:200]}")
    st_opts, raw_opts = http_req(base_url, "/api/users/options", token=token)
    if st_opts != 200 or not isinstance(json.loads(raw_opts), list):
        raise CheckFailure(f"GET /api/users/options 失败 status={st_opts}: {raw_opts[:200]}")

    tag = str(int(time.time()))
    temp_username = f"reg-rbac-{tag}"
    temp_password = f"Reg!{secrets.token_hex(8)}"
    temp_user_id: Optional[str] = None
    temp_project_id: Optional[str] = None

    try:
        st_cu, raw_cu = http_req(
            base_url,
            "/api/users",
            method="POST",
            token=token,
            data={
                "username": temp_username,
                "display_name": "Regression RBAC User",
                "email": "",
                "password": temp_password,
                "is_admin": False,
                "global_permissions": ["overall.read"],
                "is_active": True,
            },
        )
        if st_cu != 201:
            raise CheckFailure(f"创建临时非管理员用户失败 status={st_cu}: {raw_cu[:200]}")
        temp_user_id = json.loads(raw_cu)["id"]

        st_login, raw_login = http_req(
            base_url,
            "/api/auth/login",
            method="POST",
            data={"username": temp_username, "password": temp_password},
        )
        if st_login != 200:
            raise CheckFailure(f"临时非管理员登录失败 status={st_login}: {raw_login[:200]}")
        user_token = json.loads(raw_login)["token"]

        st_ume, raw_ume = http_req(base_url, "/api/auth/me", token=user_token)
        if st_ume != 200 or json.loads(raw_ume).get("is_admin") is not False:
            raise CheckFailure(f"非管理员 /api/auth/me 校验异常 status={st_ume}: {raw_ume[:200]}")

        st_u403, _ = http_req(base_url, "/api/users", token=user_token)
        if st_u403 != 403:
            raise CheckFailure(f"非管理员请求 /api/users 期望 403，实际 {st_u403}")

        st_cp, raw_cp = http_req(
            base_url,
            "/api/projects",
            method="POST",
            token=token,
            data={
                "name": f"reg-rbac-proj-{tag}",
                "description": "temporary regression RBAC check",
                "repo_url": "https://github.com/xielforever/SunMao.git",
                "default_branch": "main",
            },
        )
        if st_cp != 201:
            raise CheckFailure(f"创建临时项目失败 status={st_cp}: {raw_cp[:200]}")
        temp_project_id = json.loads(raw_cp)["id"]

        st_perm, raw_perm = http_req(
            base_url,
            f"/api/projects/{temp_project_id}/permissions",
            method="PUT",
            token=token,
            data={
                "inherit_global_permissions": False,
                "entries": [{"user_id": temp_user_id, "permissions": ["project.read"]}],
            },
        )
        if st_perm != 200:
            raise CheckFailure(f"配置项目权限矩阵失败 status={st_perm}: {raw_perm[:200]}")

        st_read, _ = http_req(base_url, f"/api/projects/{temp_project_id}", token=user_token)
        if st_read != 200:
            raise CheckFailure(f"已授权 project.read 用户读取项目期望 200，实际 {st_read}")

        st_del_deny, _ = http_req(base_url, f"/api/projects/{temp_project_id}", method="DELETE", token=user_token)
        if st_del_deny != 403:
            raise CheckFailure(f"未授权 project.delete 用户删除项目期望 403，实际 {st_del_deny}")

        return "PASS", "users/options=200; global 403 & project matrix (read=200, delete=403) + cleanup OK"
    finally:
        if temp_project_id:
            http_req(base_url, f"/api/projects/{temp_project_id}", method="DELETE", token=token)
        if temp_user_id:
            http_req(base_url, f"/api/users/{temp_user_id}", method="DELETE", token=token)


def verify_i44(
    base_url: str,
    token: str,
    kubeconfig_file: Optional[str] = None,
    k8s_namespace: str = "sunmao",
) -> str:
    st_cap, raw_cap = http_req(base_url, "/api/execution-environments/capabilities", token=token)
    if st_cap != 200:
        raise CheckFailure(f"GET /api/execution-environments/capabilities 失败 status={st_cap}: {raw_cap[:200]}")
    caps = json.loads(raw_cap)
    for k in ("kubernetes", "local_docker", "effective_default"):
        if k not in caps:
            raise CheckFailure(f"capabilities 响应缺少 '{k}': {caps}")

    st_list, raw_list = http_req(base_url, "/api/execution-environments", token=token)
    if st_list != 200 or not isinstance(json.loads(raw_list), list):
        raise CheckFailure(f"GET /api/execution-environments 失败 status={st_list}: {raw_list[:200]}")

    st_bad, raw_bad = http_req(
        base_url,
        "/api/execution-environments",
        method="POST",
        token=token,
        data={
            "name": f"reg-i44-missing-cred-{int(time.time())}",
            "kind": "remote_docker",
            "docker_host": "ssh://root@127.0.0.1",
            "auth_mode": "ssh",
            "runtime_adapter": "auto",
        },
    )
    if st_bad != 400:
        raise CheckFailure(f"SSH 缺 credential_id 期望 400，实际 {st_bad}: {raw_bad[:200]}")

    k8s_note = ""
    if kubeconfig_file:
        kc_path = Path(kubeconfig_file)
        if not kc_path.is_file():
            raise CheckFailure(f"指定的 kubeconfig 文件不存在: {kubeconfig_file}")
        kc_content = kc_path.read_text(encoding="utf-8")
        tag = str(int(time.time()))
        cred_id: Optional[str] = None
        try:
            st_cred, raw_cred = http_req(
                base_url,
                "/api/credentials",
                method="POST",
                token=token,
                data={
                    "name": f"reg-i44-k8s-{tag}",
                    "cred_type": "kubeconfig",
                    "scope": "global",
                    "data": {"content": kc_content},
                },
            )
            if st_cred != 201:
                raise CheckFailure(f"创建临时全局 kubeconfig 凭证失败 status={st_cred}: {raw_cred[:200]}")
            cred_id = json.loads(raw_cred)["id"]

            st_k8s, raw_k8s = http_req(
                base_url,
                "/api/execution-environments/test",
                method="POST",
                token=token,
                data={
                    "kind": "kubernetes",
                    "auth_mode": "kubeconfig",
                    "credential_id": cred_id,
                    "k8s_namespace": k8s_namespace,
                },
            )
            if st_k8s != 200:
                raise CheckFailure(f"外部 K8s 草稿探测接口失败 status={st_k8s}: {raw_k8s[:300]}")
            k8s_res = json.loads(raw_k8s)
            if not k8s_res.get("ok"):
                raise CheckFailure(f"外部 K8s 连通探测未通过: {raw_k8s[:300]}")
            k8s_note = f"; external K8s probe ok (ns={k8s_namespace}, version={k8s_res.get('version')})"
        finally:
            if cred_id:
                http_req(base_url, f"/api/credentials/{cred_id}", method="DELETE", token=token)

    return (
        f"capabilities(k8s={caps['kubernetes']}, local_docker={caps['local_docker']}, "
        f"default={caps['effective_default']}); env validation(400) OK{k8s_note}"
    )


def verify_ca4_extended(frontend_url: str) -> str:
    base_msg = vra.verify_ca4(frontend_url)
    html = wait_http_200(frontend_url, "/")
    m = re.search(r'src="(/assets/index-[^"]+\.js)"', html)
    if not m:
        raise CheckFailure("前端首页 HTML 未找到主 JS 静态资源引用")
    asset_path = m.group(1)
    st_js, js_body = http_req(frontend_url, asset_path)
    if st_js != 200:
        raise CheckFailure(f"拉取前端主 JS 失败 {st_js}: {asset_path}")
    for marker in ("last_build", "global_permissions", "execution-environments"):
        if marker not in js_body:
            raise CheckFailure(f"前端包 {asset_path} 缺少预期字段/路由标记 '{marker}'")
    return f"{base_msg}; #40/#43/#44 markers verified"


def parse_stages(raw_stages: List[str]) -> List[str]:
    selected: List[str] = []
    for item in raw_stages:
        for part in item.split(","):
            p = part.strip().lower()
            if not p:
                continue
            if p == "all":
                for s in ALL_STAGES:
                    if s not in selected:
                        selected.append(s)
            elif p in ALL_STAGES:
                if p not in selected:
                    selected.append(p)
            else:
                raise SystemExit(f"未知 stage '{p}'，可选值：{', '.join(ALL_STAGES)}, all")
    return selected or list(ALL_STAGES)


def main() -> int:
    parser = argparse.ArgumentParser(description="SunMao 自动化回归验收工具")
    parser.add_argument(
        "--stage",
        action="append",
        default=[],
        help="要运行的阶段（支持逗号分隔或重复传入）：local, health, i40, i41, i43, i44, ca1, ca2, ca3, ca4, all",
    )
    parser.add_argument("--base-url", default="http://127.0.0.1:8888", help="SunMao Server / Proxy 基地址")
    parser.add_argument("--frontend-url", default="", help="SunMao Frontend 基地址（留空则复用 --base-url）")
    parser.add_argument("--env-name", default=None, help="目标容器主机执行环境名称（用于 ca2 实机探测与 ca3/#48）")
    parser.add_argument(
        "--image",
        default="swr.cn-east-2.myhuaweicloud.com/dx_x2era/nginx:alpine",
        help="ca3 测试部署镜像",
    )
    parser.add_argument(
        "--registry-credential",
        default=None,
        help="ca3 镜像仓库凭证名（留空时自动匹配 swr_auth/docker_registry）",
    )
    parser.add_argument(
        "--kubeconfig-file",
        default="",
        help="可选：在 i44 中临时创建全局 kubeconfig 凭证测外部 K8s 连通性后清理",
    )
    parser.add_argument(
        "--k8s-namespace",
        default="sunmao",
        help="配合 --kubeconfig-file 探测的目标 K8s 命名空间（默认 sunmao）",
    )
    parser.add_argument(
        "--with-local-builds",
        action="store_true",
        help="在 local 阶段同步运行 cargo test --workspace -j 1 与 npm --prefix frontend run build",
    )
    parser.add_argument(
        "--require-auth",
        action="store_true",
        help="若启用鉴权阶段但缺少 SUNMAO_TOKEN/SUNMAO_PASSWORD，直接失败退出而非 SKIP",
    )
    parser.add_argument("--json-report", default="", help="可选：写入结构化 JSON 验收报告路径")
    args = parser.parse_args()

    frontend_url = args.frontend_url.strip() or args.base_url
    stages = parse_stages(args.stage)
    repo_root = SCRIPT_DIR.parent

    token: Optional[str] = None
    auth_skip_reason: Optional[str] = None
    if any(s in AUTH_REQUIRED_STAGES for s in stages):
        try:
            token, auth_skip_reason = try_resolve_token(args.base_url, args.require_auth)
        except Exception as exc:
            print(f"[FAIL] AUTH: {exc}")
            return 1

    results: List[Dict[str, Any]] = []
    failed = False

    for stage in stages:
        started = time.time()
        status = "PASS"
        detail = ""
        try:
            if stage == "local":
                detail = verify_local(repo_root, args.with_local_builds)
            elif stage == "health":
                detail = verify_health(args.base_url)
            elif stage == "ca4":
                detail = verify_ca4_extended(frontend_url)
            elif stage in AUTH_REQUIRED_STAGES and not token:
                status = "SKIP"
                detail = f"{auth_skip_reason}，跳过需鉴权阶段（设置 SUNMAO_TOKEN 或 SUNMAO_PASSWORD 后运行）"
            elif stage == "i40":
                detail = verify_i40(args.base_url, token or "")
            elif stage == "i41":
                detail = verify_i41(args.base_url, token or "")
            elif stage == "i43":
                status, detail = verify_i43(args.base_url, token or "")
            elif stage == "i44":
                detail = verify_i44(
                    args.base_url,
                    token or "",
                    args.kubeconfig_file or None,
                    args.k8s_namespace,
                )
            elif stage == "ca1":
                detail = vra.verify_ca1(args.base_url, token or "", repo_root)
            elif stage == "ca2":
                detail = vra.verify_ca2(args.base_url, token or "", args.env_name)
            elif stage == "ca3":
                if not args.env_name:
                    status = "SKIP"
                    detail = "未指定 --env-name，跳过真实容器主机双次部署（CA3 / #48）"
                else:
                    detail = vra.verify_ca3(
                        args.base_url, token or "", args.env_name, args.image, args.registry_credential
                    )
        except Exception as exc:
            status = "FAIL"
            detail = str(exc)
            failed = True

        results.append(
            {
                "stage": stage.upper(),
                "status": status,
                "detail": detail,
                "duration_secs": round(time.time() - started, 3),
            }
        )

    summary = {
        "total": len(results),
        "pass": sum(1 for r in results if r["status"] == "PASS"),
        "skip": sum(1 for r in results if r["status"] == "SKIP"),
        "fail": sum(1 for r in results if r["status"] == "FAIL"),
    }

    print("\n=== SunMao Regression Verification Summary ===")
    for item in results:
        print(f"[{item['status']}] {item['stage']} ({item['duration_secs']}s): {item['detail']}")
    print(f"Summary: total={summary['total']} pass={summary['pass']} skip={summary['skip']} fail={summary['fail']}")

    if args.json_report:
        report_path = Path(args.json_report)
        report_path.parent.mkdir(parents=True, exist_ok=True)
        payload = {
            "generated_at": datetime.now(timezone.utc).isoformat(),
            "base_url": args.base_url,
            "frontend_url": frontend_url,
            "summary": summary,
            "results": results,
        }
        report_path.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
        print(f"JSON report written to: {report_path}")

    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
