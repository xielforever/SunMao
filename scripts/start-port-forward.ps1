<#
.SYNOPSIS
    SunMao CCE 本地端口映射启动脚本（带断线自动重连）
.DESCRIPTION
    将华为云 CCE sunmao 命名空间中的 svc/sunmao 映射至本机：
      - 127.0.0.1:8888  -> svc/sunmao:80   (前端与 /api 代理)
      - 127.0.0.1:18088 -> svc/sunmao:8080 (后端 API 直连)
#>
param(
    [int]$WebPort = 8888,
    [int]$ApiPort = 18088,
    [string]$Namespace = 'sunmao',
    [string]$Service = 'sunmao',
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'
$Host.UI.RawUI.WindowTitle = "SunMao CCE Port-Forward ($WebPort -> 80, $ApiPort -> 8080)"

$RepoRoot = Split-Path -Parent $PSScriptRoot
$KubeConfig = Join-Path $RepoRoot 'sunmao-kubeconfig.yaml'

function Resolve-Kubectl {
    $cmd = Get-Command kubectl -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $fallback = Join-Path $env:USERPROFILE '.local\bin\kubectl.exe'
    if (Test-Path $fallback) { return $fallback }
    return $null
}

function Pause-OnError {
    param([string]$Message)
    Write-Host ""
    Write-Host "[错误] $Message" -ForegroundColor Red
    if (-not $DryRun) {
        Read-Host "按回车键退出"
    }
    exit 1
}

$Kubectl = Resolve-Kubectl
if (-not $Kubectl) {
    Pause-OnError "未找到 kubectl.exe，请先安装 kubectl 或确认 $env:USERPROFILE\.local\bin\kubectl.exe 存在。"
}
if (-not (Test-Path $KubeConfig)) {
    Pause-OnError "未找到 kubeconfig 文件: $KubeConfig"
}

Write-Host "==================================================" -ForegroundColor Cyan
Write-Host "  SunMao CCE 本地端口映射" -ForegroundColor Cyan
Write-Host "==================================================" -ForegroundColor Cyan
Write-Host "  工作目录  : $RepoRoot"
Write-Host "  KubeConfig: $KubeConfig"
Write-Host "  Kubectl   : $Kubectl"
Write-Host "  命名空间  : $Namespace / svc/$Service"
Write-Host "  前端入口  : http://127.0.0.1:$WebPort" -ForegroundColor Green
Write-Host "  后端健康  : http://127.0.0.1:$ApiPort/readyz" -ForegroundColor Green
Write-Host "==================================================" -ForegroundColor Cyan
Write-Host ""

# 检查端口是否已被占用
$occupied = @()
foreach ($p in @($WebPort, $ApiPort)) {
    $listeners = Get-NetTCPConnection -LocalPort $p -State Listen -ErrorAction SilentlyContinue
    if ($listeners) {
        foreach ($l in $listeners) {
            $proc = Get-Process -Id $l.OwningProcess -ErrorAction SilentlyContinue
            $occupied += [PSCustomObject]@{
                Port = $p
                Pid  = $l.OwningProcess
                Name = if ($proc) { $proc.ProcessName } else { 'unknown' }
            }
        }
    }
}

if ($occupied.Count -gt 0) {
    Write-Host "[提示] 检测到以下本地端口已被监听：" -ForegroundColor Yellow
    $occupied | Format-Table -AutoSize | Out-String | Write-Host
    $kubectlPids = ($occupied | Where-Object { $_.Name -eq 'kubectl' } | Select-Object -ExpandProperty Pid -Unique)
    if ($kubectlPids.Count -gt 0 -and -not $DryRun) {
        $ans = Read-Host "是否结束已有 kubectl 映射进程 (PID: $($kubectlPids -join ', ')) 并由当前窗口接管? [y/N]"
        if ($ans -match '^(y|yes)$') {
            foreach ($pidVal in $kubectlPids) {
                Stop-Process -Id $pidVal -Force -ErrorAction SilentlyContinue
            }
            Start-Sleep -Seconds 1
        } else {
            Write-Host "保留现有映射，你可以直接访问 http://127.0.0.1:$WebPort" -ForegroundColor Green
            Read-Host "按回车键退出"
            exit 0
        }
    } elseif (-not $DryRun) {
        Pause-OnError "端口已被非 kubectl 进程占用，请先释放端口或指定其他 -WebPort / -ApiPort 参数。"
    }
}

if ($DryRun) {
    Write-Host "[DryRun] 校验通过，未启动端口转发。" -ForegroundColor Green
    exit 0
}

Write-Host "正在启动端口转发（断线将每 2 秒自动重连，按 Ctrl+C 停止）..." -ForegroundColor Yellow
Write-Host ""

while ($true) {
    $ts = Get-Date -Format 'yyyy-MM-dd HH:mm:ss'
    Write-Host "[$ts] 启动 kubectl port-forward..." -ForegroundColor DarkGray
    & $Kubectl --kubeconfig $KubeConfig -n $Namespace port-forward --address 127.0.0.1 "svc/$Service" "${WebPort}:80" "${ApiPort}:8080"
    $code = $LASTEXITCODE
    $ts2 = Get-Date -Format 'yyyy-MM-dd HH:mm:ss'
    Write-Host "[$ts2] 端口转发已断开 (exit=$code)，2 秒后自动重连..." -ForegroundColor Yellow
    Start-Sleep -Seconds 2
}
