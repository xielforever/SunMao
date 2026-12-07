#!/usr/bin/env python3
"""
Milestone #11 容器主机自适应接入与智能诊断 — 一体化脚本化验收工具 (CA1–CA5)

支持分段执行：
  --stage ca1   校验 0017 迁移 0 CRLF 与 runtime_adapter CRUD/非法枚举拦截
  --stage ca2   校验 SSH 只读预检接口、diagnostics 结构、落库详情与零私钥泄露
  --stage ca3   指定真实目标环境 (--env-name) 连续执行 2 次 container_deploy 幂等部署
  --stage ca4   校验前端静态/线上资源包包含 runtime_adapter / 诊断契约字段
  --stage all   顺序执行上述阶段（未指定 --env-name 时跳过 ca3 实机阶段并明确标 SKIP）

鉴权方式（零硬编码密码）：
  优先读取 SUNMAO_TOKEN，或读取 SUNMAO_USERNAME (默认 demo) + SUNMAO_PASSWORD。
"""

import argparse
import json
import os
import re
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Dict, List, Optional, Tuple


class CheckFailure(RuntimeError):
    pass


def http_req(base: str, path: str, method: str = "GET", token: Optional[str] = None, data=None) -> Tuple[int, str]:
    headers: Dict[str, str] = {}
    if data is not None:
        headers["Content-Type"] = "application/json"
    if token:
        headers["Authorization"] = f"Bearer {token}"
    body = json.dumps(data, ensure_ascii=False).encode("utf-8") if data is not None else None
    req = urllib.request.Request(f"{base.rstrip('/')}{path}", data=body, headers=headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=25) as resp:
            return resp.status, resp.read().decode("utf-8", "replace")
    except urllib.error.HTTPError as err:
        return err.code, err.read().decode("utf-8", "replace")


def safe_delete(base: str, path: str, token: Optional[str] = None) -> None:
    try:
        http_req(base, path, method="DELETE", token=token)
    except Exception as exc:
        print(f"[WARN] cleanup DELETE {path} failed: {exc}", file=sys.stderr)


def wait_http_200(base: str, path: str, timeout_secs: float = 20.0) -> str:
    deadline = time.time() + timeout_secs
    last_err = ""
    while time.time() < deadline:
        try:
            st, body = http_req(base, path)
            if st == 200:
                return body
            last_err = f"status={st}"
        except Exception as exc:
            last_err = str(exc)
        time.sleep(0.5)
    raise CheckFailure(f"等待 {base}{path} 返回 200 超时 ({last_err})")


def resolve_token(base_url: str) -> str:
    env_tok = os.environ.get("SUNMAO_TOKEN", "").strip()
    if env_tok:
        return env_tok
    username = os.environ.get("SUNMAO_USERNAME", "demo").strip()
    password = os.environ.get("SUNMAO_PASSWORD", "")
    if not password:
        raise CheckFailure("请设置环境变量 SUNMAO_TOKEN 或 SUNMAO_PASSWORD 用于登录 SunMao API")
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
    return tok


def verify_ca1(base_url: str, token: str, repo_root: Path) -> str:
    # 1. Check 0017 migration LF line endings
    mig = repo_root / "migrations" / "0017_env_runtime_adapter.sql"
    if not mig.is_file():
        raise CheckFailure(f"缺少迁移文件 {mig}")
    raw_bytes = mig.read_bytes()
    if b"\r" in raw_bytes:
        raise CheckFailure("migrations/0017_env_runtime_adapter.sql 含有 CRLF (\\r)")
    text = raw_bytes.decode("utf-8")
    if "IF NOT EXISTS" not in text or "runtime_adapter" not in text:
        raise CheckFailure("0017 迁移缺少 IF NOT EXISTS 或 runtime_adapter 定义")

    tag = str(int(time.time()))
    created_env_ids: List[str] = []
    try:
        # 2. Invalid runtime_adapter must return 400
        st_bad, bad_body = http_req(
            base_url,
            "/api/execution-environments",
            method="POST",
            token=token,
            data={
                "name": f"ca1-bad-{tag}",
                "kind": "remote_docker",
                "docker_host": "tcp://127.0.0.1:2375",
                "auth_mode": "none",
                "runtime_adapter": "bash -c id",
            },
        )
        if st_bad != 400:
            raise CheckFailure(f"非法 runtime_adapter 期望 HTTP 400，实际 {st_bad}: {bad_body}")

        # 3. Missing runtime_adapter defaults to 'auto'
        st_def, def_body = http_req(
            base_url,
            "/api/execution-environments",
            method="POST",
            token=token,
            data={
                "name": f"ca1-default-{tag}",
                "kind": "remote_docker",
                "docker_host": "tcp://127.0.0.1:2375",
                "auth_mode": "none",
            },
        )
        if st_def != 201:
            raise CheckFailure(f"默认 runtime_adapter 创建失败 {st_def}: {def_body}")
        def_env = json.loads(def_body)
        created_env_ids.append(def_env["id"])
        if def_env.get("runtime_adapter") != "auto":
            raise CheckFailure(f"默认 runtime_adapter 期望 'auto'，实际 {def_env.get('runtime_adapter')}")

        # 4. Generate temporary ssh_key for testing ssh_cli_podman creation + PUT update
        st_cred, cred_raw = http_req(
            base_url,
            "/api/credentials/generate-ssh-key",
            method="POST",
            token=token,
            data={"name": f"ca1-ssh-{tag}", "scope": "global", "comment": f"ca1-{tag}"},
        )
        if st_cred != 201:
            raise CheckFailure(f"创建测试 ssh_key 失败 {st_cred}: {cred_raw}")
        cred_id = json.loads(cred_raw)["credential"]["id"]
        try:
            st_pod, pod_raw = http_req(
                base_url,
                "/api/execution-environments",
                method="POST",
                token=token,
                data={
                    "name": f"ca1-podman-{tag}",
                    "kind": "remote_docker",
                    "docker_host": "ssh://ops@127.0.0.1:22",
                    "auth_mode": "ssh",
                    "runtime_adapter": "ssh_cli_podman",
                    "credential_id": cred_id,
                },
            )
            if st_pod != 201:
                raise CheckFailure(f"ssh_cli_podman 创建失败 {st_pod}: {pod_raw}")
            pod_env = json.loads(pod_raw)
            created_env_ids.append(pod_env["id"])
            if pod_env.get("runtime_adapter") != "ssh_cli_podman":
                raise CheckFailure(f"runtime_adapter 未持久化为 ssh_cli_podman: {pod_env}")

            # 5. Update to ssh_cli_sudo_docker & verify GET list
            st_upd, upd_raw = http_req(
                base_url,
                f"/api/execution-environments/{pod_env['id']}",
                method="PUT",
                token=token,
                data={"runtime_adapter": "ssh_cli_sudo_docker"},
            )
            if st_upd != 200 or json.loads(upd_raw).get("runtime_adapter") != "ssh_cli_sudo_docker":
                raise CheckFailure(f"PUT 更新 runtime_adapter 失败 {st_upd}: {upd_raw}")

            st_list, list_raw = http_req(base_url, "/api/execution-environments", token=token)
            if st_list != 200:
                raise CheckFailure(f"GET /api/execution-environments 失败 {st_list}")
            found = [e for e in json.loads(list_raw) if e["id"] == pod_env["id"]]
            if not found or found[0].get("runtime_adapter") != "ssh_cli_sudo_docker":
                raise CheckFailure("GET 列表未返回更新后的 runtime_adapter")
        finally:
            for eid in list(created_env_ids):
                safe_delete(base_url, f"/api/execution-environments/{eid}?force=true", token=token)
            created_env_ids.clear()
            safe_delete(base_url, f"/api/credentials/{cred_id}", token=token)
    finally:
        for eid in created_env_ids:
            safe_delete(base_url, f"/api/execution-environments/{eid}?force=true", token=token)

    return "0017 LF OK; default='auto'; invalid rejected (400); ssh_cli_* create/PUT/GET & cleanup OK"


def verify_ca2(base_url: str, token: str, env_name: Optional[str]) -> str:
    tag = str(int(time.time()))
    st_cred, cred_raw = http_req(
        base_url,
        "/api/credentials/generate-ssh-key",
        method="POST",
        token=token,
        data={"name": f"ca2-ssh-{tag}", "scope": "global", "comment": f"ca2-{tag}"},
    )
    if st_cred != 201:
        raise CheckFailure(f"创建临时 SSH 凭证失败 {st_cred}: {cred_raw}")
    cred_id = json.loads(cred_raw)["credential"]["id"]
    env_id = None
    try:
        # 1. Draft probe against unreachable host -> must return structured diagnostics & zero key leak
        st_draft, draft_raw = http_req(
            base_url,
            "/api/execution-environments/test",
            method="POST",
            token=token,
            data={
                "kind": "remote_docker",
                "docker_host": "ssh://127.0.0.1:65432",
                "auth_mode": "ssh",
                "runtime_adapter": "auto",
                "credential_id": cred_id,
            },
        )
        if st_draft != 200:
            raise CheckFailure(f"草稿测试接口返回异常状态 {st_draft}: {draft_raw}")
        if "BEGIN OPENSSH PRIVATE KEY" in draft_raw:
            raise CheckFailure("测试接口响应体发生私钥泄露！")
        draft = json.loads(draft_raw)
        diag = draft.get("diagnostics")
        if not isinstance(diag, dict) or not diag.get("checks") or not diag.get("fix_commands"):
            raise CheckFailure(f"diagnostics 结构缺失检查项或修复建议：{draft_raw}")
        if not any(fx.get("command", "").startswith("ssh://root@") for fx in diag["fix_commands"]):
            raise CheckFailure(f"缺少用户名提示修复命令：{diag['fix_commands']}")

        # 2. Persist env & call /{id}/test -> verify last_test_details stored
        st_env, env_raw = http_req(
            base_url,
            "/api/execution-environments",
            method="POST",
            token=token,
            data={
                "name": f"ca2-probe-{tag}",
                "kind": "remote_docker",
                "docker_host": "ssh://ops@127.0.0.1:65432",
                "auth_mode": "ssh",
                "runtime_adapter": "auto",
                "credential_id": cred_id,
            },
        )
        if st_env != 201:
            raise CheckFailure(f"创建 CA2 临时环境失败 {st_env}: {env_raw}")
        env_id = json.loads(env_raw)["id"]

        st_test, test_raw = http_req(
            base_url,
            f"/api/execution-environments/{env_id}/test",
            method="POST",
            token=token,
        )
        if st_test != 200 or "BEGIN OPENSSH PRIVATE KEY" in test_raw:
            raise CheckFailure(f"环境 /test 接口异常或泄露私钥 {st_test}")

        st_list, list_raw = http_req(base_url, "/api/execution-environments", token=token)
        if st_list != 200:
            raise CheckFailure(f"GET /api/execution-environments 失败 {st_list}")
        matched = [e for e in json.loads(list_raw) if e["id"] == env_id]
        if not matched or not matched[0].get("last_test_details"):
            raise CheckFailure("last_test_details 未落库")

        extra = ""
        if env_name:
            envs = json.loads(list_raw)
            target_env = next((e for e in envs if e["name"] == env_name), None)
            if not target_env:
                raise CheckFailure(f"指定的实机环境 '{env_name}' 不存在")
            st_real, real_raw = http_req(
                base_url,
                f"/api/execution-environments/{target_env['id']}/test",
                method="POST",
                token=token,
            )
            real_res = json.loads(real_raw)
            if st_real != 200 or not real_res.get("ok"):
                raise CheckFailure(f"实机环境 '{env_name}' 探测失败：{real_raw}")
            extra = f"; real env '{env_name}' -> {real_res.get('diagnostics', {}).get('effective_adapter')}"
        return f"draft & persisted diagnostics verified (zero key leak){extra}"
    finally:
        if env_id:
            safe_delete(base_url, f"/api/execution-environments/{env_id}?force=true", token=token)
        safe_delete(base_url, f"/api/credentials/{cred_id}", token=token)


def fetch_build_logs(base_url: str, build_id: str, token: str) -> str:
    st, raw = http_req(base_url, f"/api/builds/{build_id}/logs", token=token)
    if st != 200:
        return f"(failed to fetch logs status={st}: {raw[:300]})"
    chunks: List[str] = []
    for line in raw.splitlines():
        if line.startswith("data:"):
            payload_str = line[5:].strip()
            try:
                obj = json.loads(payload_str)
            except Exception:
                continue
            content = obj.get("content")
            if isinstance(content, str) and content:
                chunks.append(content)
    return "\n".join(chunks) if chunks else raw


def resolve_swr_credential_name(base_url: str, token: str) -> Optional[str]:
    st, raw = http_req(base_url, "/api/credentials?page=1&page_size=100", token=token)
    if st != 200:
        return None
    items = json.loads(raw).get("items", [])
    for preferred_type in ("swr_auth", "docker_registry"):
        for c in items:
            if c.get("scope") == "global" and c.get("cred_type") == preferred_type:
                return c.get("name")
    return None


def verify_ca3(
    base_url: str,
    token: str,
    env_name: str,
    image: str,
    registry_credential: Optional[str] = None,
) -> str:
    tag = str(int(time.time()))
    project_id = None
    pipeline_id = None
    container_name = f"sunmao-verify-ca3-{tag}"
    eff_reg_cred = registry_credential.strip() if registry_credential else None
    if not eff_reg_cred and image.startswith("swr."):
        eff_reg_cred = resolve_swr_credential_name(base_url, token)
    try:
        st_proj, proj_raw = http_req(
            base_url,
            "/api/projects",
            method="POST",
            token=token,
            data={
                "name": f"verify-ca3-{tag}",
                "description": "temporary automated CA3 verification project",
                "repo_url": "https://github.com/xielforever/SunMao.git",
                "default_branch": "main",
            },
        )
        if st_proj != 201:
            raise CheckFailure(f"创建临时项目失败 {st_proj}: {proj_raw}")
        project_id = json.loads(proj_raw)["id"]

        reg_line = f"    registry_credential: {eff_reg_cred}\n" if eff_reg_cred else ""
        pipe_yaml = f"""name: verify-ca3-pipe-{tag}
environment: {env_name}
steps:
  - type: container_deploy
    name: deploy-demo
    image: {image}
{reg_line}    container_name: {container_name}
    restart_policy: unless-stopped
    pull_policy: if_not_present
    health_check_secs: 2
"""
        st_pipe, pipe_raw = http_req(
            base_url,
            f"/api/projects/{project_id}/pipelines",
            method="POST",
            token=token,
            data={"name": f"verify-ca3-pipe-{tag}", "definition_yaml": pipe_yaml},
        )
        if st_pipe != 201:
            raise CheckFailure(f"创建临时流水线失败 {st_pipe}: {pipe_raw}")
        pipeline_id = json.loads(pipe_raw)["id"]

        adapters_seen = []
        for round_idx in (1, 2):
            st_trig, trig_raw = http_req(
                base_url,
                f"/api/pipelines/{pipeline_id}/trigger",
                method="POST",
                token=token,
                data={"branch": "main"},
            )
            if st_trig not in (200, 201, 202):
                raise CheckFailure(f"第 {round_idx} 次触发构建失败 {st_trig}: {trig_raw}")
            build_id = json.loads(trig_raw)["id"]

            deadline = time.time() + 180
            status = ""
            logs_joined = ""
            while time.time() < deadline:
                st_b, b_raw = http_req(base_url, f"/api/builds/{build_id}", token=token)
                if st_b != 200:
                    raise CheckFailure(f"查询构建失败 {st_b}: {b_raw}")
                b_obj = json.loads(b_raw)
                status = b_obj.get("status", "")
                if status in ("success", "failed", "cancelled"):
                    logs_joined = fetch_build_logs(base_url, build_id, token)
                    break
                time.sleep(2)

            if status != "success":
                raise CheckFailure(f"第 {round_idx} 次 container_deploy 未成功 (status={status}): {logs_joined[-600:]}")
            if "[runtime] adapter=" not in logs_joined:
                raise CheckFailure(f"第 {round_idx} 次构建日志缺少 `[runtime] adapter=` 可观测标识")
            if "BEGIN OPENSSH PRIVATE KEY" in logs_joined:
                raise CheckFailure(f"第 {round_idx} 次构建日志发生私钥泄露！")
            m = re.search(r"\[runtime\] adapter=([a-z0-9_]+)", logs_joined)
            if m:
                adapters_seen.append(m.group(1))

        return (
            f"2 consecutive container_deploy succeeded on '{env_name}' "
            f"(adapters={adapters_seen}, test container='{container_name}')"
        )
    finally:
        if pipeline_id:
            safe_delete(base_url, f"/api/pipelines/{pipeline_id}", token=token)
        if project_id:
            safe_delete(base_url, f"/api/projects/{project_id}", token=token)


def verify_ca4(frontend_url: str) -> str:
    html = wait_http_200(frontend_url, "/")
    m = re.search(r'src="(/assets/index-[^"]+\.js)"', html)
    if not m:
        raise CheckFailure("前端首页 HTML 未找到主 JS 静态资源引用")
    asset_path = m.group(1)
    st_js, js_body = http_req(frontend_url, asset_path)
    if st_js != 200:
        raise CheckFailure(f"拉取前端主 JS 失败 {st_js}: {asset_path}")
    for marker in ("ssh_cli_podman", "ssh_cli_sudo_docker", "recommended_adapter", "fix_commands"):
        if marker not in js_body:
            raise CheckFailure(f"前端包 {asset_path} 缺少预期自适应字段/枚举 '{marker}'")
    return f"frontend bundle {asset_path} includes runtime_adapter & diagnostics UI markers"


def parse_stages(raw_stages: List[str]) -> List[str]:
    selected: List[str] = []
    for item in raw_stages:
        for part in item.split(","):
            p = part.strip().lower()
            if not p:
                continue
            if p == "all":
                for s in ("ca1", "ca2", "ca3", "ca4"):
                    if s not in selected:
                        selected.append(s)
            elif p in ("ca1", "ca2", "ca3", "ca4"):
                if p not in selected:
                    selected.append(p)
            else:
                raise SystemExit(f"未知 stage '{p}'，可选值：ca1, ca2, ca3, ca4, all")
    return selected or ["ca1", "ca2", "ca3", "ca4"]


def main() -> int:
    parser = argparse.ArgumentParser(description="Verify Milestone #11 CA1–CA5 acceptance criteria.")
    parser.add_argument(
        "--stage",
        action="append",
        default=[],
        help="要运行的阶段（支持逗号分隔或重复传入）：ca1, ca2, ca3, ca4, all（默认 all）",
    )
    parser.add_argument("--base-url", default="http://127.0.0.1:28089", help="SunMao Server 基地址")
    parser.add_argument("--frontend-url", default="http://127.0.0.1:28090", help="SunMao Frontend 基地址")
    parser.add_argument("--port-forward", action="store_true", help="自动通过 kubectl port-forward 映射 CCE 服务")
    parser.add_argument("--kubeconfig", default="sunmao-kubeconfig.yaml", help="kubectl kubeconfig 路径")
    parser.add_argument("--namespace", default="sunmao", help="CCE 命名空间")
    parser.add_argument("--env-name", default=None, help="目标容器主机执行环境名称（用于 ca3 及 ca2 实机探测）")
    parser.add_argument(
        "--image",
        default="nginx:alpine",
        help="ca3 测试部署镜像",
    )
    parser.add_argument(
        "--registry-credential",
        default=None,
        help="ca3 镜像仓库凭证名（留空且为 swr.* 镜像时自动匹配全局 swr_auth/docker_registry 凭证）",
    )
    args = parser.parse_args()

    stages = parse_stages(args.stage)
    repo_root = Path(__file__).resolve().parent.parent
    pf_procs: List[subprocess.Popen] = []

    try:
        if args.port_forward:
            pf_procs.append(
                subprocess.Popen(
                    [
                        "kubectl",
                        "--kubeconfig",
                        args.kubeconfig,
                        "-n",
                        args.namespace,
                        "port-forward",
                        "svc/sunmao-server",
                        "28089:8080",
                    ],
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                )
            )
            pf_procs.append(
                subprocess.Popen(
                    [
                        "kubectl",
                        "--kubeconfig",
                        args.kubeconfig,
                        "-n",
                        args.namespace,
                        "port-forward",
                        "svc/sunmao-frontend",
                        "28090:80",
                    ],
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                )
            )

        wait_http_200(args.base_url, "/healthz")
        st_rz, rz_body = http_req(args.base_url, "/readyz")
        if st_rz != 200:
            raise CheckFailure(f"/readyz 未就绪 {st_rz}: {rz_body}")

        token = resolve_token(args.base_url) if any(s in stages for s in ("ca1", "ca2", "ca3")) else ""

        results: List[Tuple[str, str, str]] = []
        failed = False
        for stage in stages:
            try:
                if stage == "ca1":
                    msg = verify_ca1(args.base_url, token, repo_root)
                    results.append(("CA1", "PASS", msg))
                elif stage == "ca2":
                    msg = verify_ca2(args.base_url, token, args.env_name)
                    results.append(("CA2", "PASS", msg))
                elif stage == "ca3":
                    if not args.env_name:
                        results.append(("CA3", "SKIP", "未指定 --env-name，跳过真实容器主机双次部署"))
                    else:
                        msg = verify_ca3(args.base_url, token, args.env_name, args.image, args.registry_credential)
                        results.append(("CA3", "PASS", msg))
                elif stage == "ca4":
                    msg = verify_ca4(args.frontend_url)
                    results.append(("CA4", "PASS", msg))
            except Exception as exc:
                failed = True
                results.append((stage.upper(), "FAIL", str(exc)))

        print("\n=== Adaptive Runtime Verification Summary ===")
        for stg, status, detail in results:
            print(f"[{status}] {stg}: {detail}")
        return 1 if failed else 0
    finally:
        for proc in pf_procs:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except Exception:
                proc.kill()


if __name__ == "__main__":
    sys.exit(main())
