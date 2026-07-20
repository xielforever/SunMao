#!/usr/bin/env bash
# test_kaniko.sh - 独立验证 Kaniko Pod 可在 K8s 集群中运行
#
# 用法:
#   ./scripts/test_kaniko.sh [namespace]
#
# 验证步骤:
#   1. 创建测试 Kaniko Pod（构建一个简单 Dockerfile）
#   2. 等待 Pod 完成
#   3. 获取日志
#   4. 清理 Pod

set -euo pipefail

NAMESPACE="${1:-sunmao-builds}"
POD_NAME="kaniko-test-$(date +%s)"
KANIKO_IMAGE="${KANIKO_IMAGE:-gcr.io/kaniko-project/executor:v1.23.2}"

echo "=== Kaniko Pod Test ==="
echo "Namespace:    ${NAMESPACE}"
echo "Pod Name:     ${POD_NAME}"
echo "Kaniko Image: ${KANIKO_IMAGE}"
echo ""

# 确保命名空间存在
echo "[1/5] Ensuring namespace exists..."
kubectl create namespace "${NAMESPACE}" --dry-run=client -o yaml | kubectl apply -f - 2>/dev/null || true

# 创建测试 ConfigMap（包含简单 Dockerfile）
echo "[2/5] Creating test Dockerfile ConfigMap..."
kubectl create configmap "${POD_NAME}-dockerfile" \
    --namespace="${NAMESPACE}" \
    --from-literal=Dockerfile='FROM alpine:3.19
RUN echo "Hello from Kaniko test" > /hello.txt
CMD ["cat", "/hello.txt"]' \
    --dry-run=client -o yaml | kubectl apply -f -

# 创建 Kaniko Pod
echo "[3/5] Creating Kaniko Pod..."
cat <<EOF | kubectl apply -f -
apiVersion: v1
kind: Pod
metadata:
  name: ${POD_NAME}
  namespace: ${NAMESPACE}
  labels:
    app.kubernetes.io/managed-by: sunmao-test
spec:
  restartPolicy: Never
  containers:
  - name: kaniko
    image: ${KANIKO_IMAGE}
    args:
    - "--dockerfile=Dockerfile"
    - "--context=dir:///workspace"
    - "--no-push"
    - "--verbosity=info"
    volumeMounts:
    - name: dockerfile
      mountPath: /workspace/Dockerfile
      subPath: Dockerfile
    resources:
      requests:
        cpu: "500m"
        memory: "1Gi"
      limits:
        cpu: "2"
        memory: "4Gi"
  volumes:
  - name: dockerfile
    configMap:
      name: ${POD_NAME}-dockerfile
EOF

# 等待 Pod 完成
echo "[4/5] Waiting for Pod to complete (timeout: 300s)..."
if kubectl wait --for=condition=Ready=false --timeout=300s "pod/${POD_NAME}" -n "${NAMESPACE}" 2>/dev/null; then
    PHASE=$(kubectl get pod "${POD_NAME}" -n "${NAMESPACE}" -o jsonpath='{.status.phase}')
    echo "  Pod phase: ${PHASE}"
else
    # Pod 可能已经完成（Succeeded/Failed 不是 Ready）
    PHASE=$(kubectl get pod "${POD_NAME}" -n "${NAMESPACE}" -o jsonpath='{.status.phase}' 2>/dev/null || echo "Unknown")
    echo "  Pod phase: ${PHASE}"
fi

# 获取日志
echo "[5/5] Getting Pod logs..."
echo "--- Kaniko Logs ---"
kubectl logs "${POD_NAME}" -n "${NAMESPACE}" 2>/dev/null || echo "(no logs available)"
echo "--- End Logs ---"

# 检查结果
PHASE=$(kubectl get pod "${POD_NAME}" -n "${NAMESPACE}" -o jsonpath='{.status.phase}' 2>/dev/null || echo "Unknown")
echo ""
echo "Final Pod phase: ${PHASE}"

# 清理
echo ""
echo "Cleaning up..."
kubectl delete pod "${POD_NAME}" -n "${NAMESPACE}" --ignore-not-found
kubectl delete configmap "${POD_NAME}-dockerfile" -n "${NAMESPACE}" --ignore-not-found

echo ""
if [[ "$PHASE" == "Succeeded" ]]; then
    echo "=== Kaniko Test PASSED ==="
else
    echo "=== Kaniko Test FAILED (phase: ${PHASE}) ==="
    exit 1
fi
