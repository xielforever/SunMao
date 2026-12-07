<#
.SYNOPSIS
    SunMao 一键回归验收脚本（Windows PowerShell 5.1 兼容）
.DESCRIPTION
    调用 scripts/verify_regression.py 对本地基线、HTTP 健康/鉴权、#40/#41/#43/#44 及 CA1–CA4 进行可重复回归校验。
    可通过环境变量 SUNMAO_TOKEN，或 SUNMAO_USERNAME (默认 admin) + SUNMAO_PASSWORD 提供登录凭据。
.EXAMPLE
    .\scripts\run_regression.ps1 -Stage local,health,ca4
    $env:SUNMAO_TOKEN = "<jwt>"; .\scripts\run_regression.ps1 -RequireAuth
    $env:SUNMAO_TOKEN = "<jwt>"; .\scripts\run_regression.ps1 -EnvName "113-docker" -WithLocalBuilds -RequireAuth
#>
param(
    [string]$BaseUrl = "http://127.0.0.1:8888",
    [string]$FrontendUrl = "",
    [string]$Stage = "all",
    [string]$EnvName = "",
    [string]$Image = "swr.cn-east-2.myhuaweicloud.com/dx_x2era/nginx:alpine",
    [string]$RegistryCredential = "",
    [string]$KubeconfigFile = "",
    [string]$K8sNamespace = "sunmao",
    [switch]$WithLocalBuilds,
    [switch]$RequireAuth,
    [string]$JsonReport = ""
)

$ErrorActionPreference = "Stop"
$scriptPath = Join-Path $PSScriptRoot "verify_regression.py"

$pyArgs = @($scriptPath, "--base-url", $BaseUrl, "--stage", $Stage, "--image", $Image)
if ($FrontendUrl) {
    $pyArgs += @("--frontend-url", $FrontendUrl)
}
if ($EnvName) {
    $pyArgs += @("--env-name", $EnvName)
}
if ($RegistryCredential) {
    $pyArgs += @("--registry-credential", $RegistryCredential)
}
if ($KubeconfigFile) {
    $pyArgs += @("--kubeconfig-file", $KubeconfigFile, "--k8s-namespace", $K8sNamespace)
}
if ($WithLocalBuilds) {
    $pyArgs += "--with-local-builds"
}
if ($RequireAuth) {
    $pyArgs += "--require-auth"
}
if ($JsonReport) {
    $pyArgs += @("--json-report", $JsonReport)
}

& python @pyArgs
exit $LASTEXITCODE
