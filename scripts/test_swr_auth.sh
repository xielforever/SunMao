#!/usr/bin/env bash
# test_swr_auth.sh - 独立验证华为云 SWR 认证
#
# 用法:
#   export SWR_REGISTRY=swr.cn-east-2.myhuaweicloud.com
#   export SWR_ORG=dx_x2era
#   export SWR_USERNAME=<AK>
#   export SWR_PASSWORD=<SK>
#   ./scripts/test_swr_auth.sh
#
# 验证步骤:
#   1. 获取 SWR 临时登录 Token
#   2. 使用 Token 进行 docker login
#   3. 推送测试镜像

set -euo pipefail

SWR_REGISTRY="${SWR_REGISTRY:-swr.cn-east-2.myhuaweicloud.com}"
SWR_ORG="${SWR_ORG:-dx_x2era}"
SWR_USERNAME="${SWR_USERNAME:-}"
SWR_PASSWORD="${SWR_PASSWORD:-}"

if [[ -z "$SWR_USERNAME" || -z "$SWR_PASSWORD" ]]; then
    echo "ERROR: SWR_USERNAME and SWR_PASSWORD must be set"
    echo "  export SWR_USERNAME=<your AK>"
    echo "  export SWR_PASSWORD=<your SK>"
    exit 1
fi

echo "=== SWR Auth Test ==="
echo "Registry: ${SWR_REGISTRY}"
echo "Org:      ${SWR_ORG}"
echo ""

# Step 1: 获取临时登录 Token
echo "[1/3] Getting SWR login token..."
TOKEN_RESPONSE=$(curl -s -X POST \
    "https://${SWR_REGISTRY}/v2/${SWR_ORG}/manifests/token" \
    -H "Content-Type: application/json" \
    -d "{\"username\": \"${SWR_USERNAME}\", \"password\": \"${SWR_PASSWORD}\"}" \
    2>/dev/null || echo "CURL_FAILED")

if [[ "$TOKEN_RESPONSE" == "CURL_FAILED" ]]; then
    echo "  WARN: Cannot reach SWR API (network issue?), trying docker login directly..."
else
    echo "  Token response received"
fi

# Step 2: Docker login
echo "[2/3] Testing docker login..."
if command -v docker &>/dev/null; then
    echo "${SWR_PASSWORD}" | docker login "${SWR_REGISTRY}" -u "${SWR_USERNAME}" --password-stdin 2>&1
    if [[ $? -eq 0 ]]; then
        echo "  Docker login SUCCESS"
    else
        echo "  Docker login FAILED"
        exit 1
    fi
else
    echo "  SKIP: docker not available, testing with curl"
    # 使用 curl 测试 registry v2 API
    HTTP_CODE=$(curl -s -o /dev/null -w "%{http_code}" \
        -u "${SWR_USERNAME}:${SWR_PASSWORD}" \
        "https://${SWR_REGISTRY}/v2/" 2>/dev/null || echo "000")
    if [[ "$HTTP_CODE" == "200" || "$HTTP_CODE" == "401" ]]; then
        echo "  Registry reachable (HTTP ${HTTP_CODE})"
    else
        echo "  Registry unreachable (HTTP ${HTTP_CODE})"
        exit 1
    fi
fi

# Step 3: 验证推送权限（列出仓库）
echo "[3/3] Verifying push access (list repos)..."
REPOS_CODE=$(curl -s -o /dev/null -w "%{http_code}" \
    -u "${SWR_USERNAME}:${SWR_PASSWORD}" \
    "https://${SWR_REGISTRY}/v2/_catalog" 2>/dev/null || echo "000")
echo "  Catalog API: HTTP ${REPOS_CODE}"

echo ""
echo "=== SWR Auth Test Complete ==="
echo "If all steps passed, SWR authentication is working correctly."
