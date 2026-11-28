<#
.SYNOPSIS
    SunMao CCE 本地端口映射启动脚本（支持前后端独立 Service 与断线自动重连）
.DESCRIPTION
    将华为云 CCE sunmao 命名空间中的前后端 Service 分别映射至本机：
      - 127.0.0.1:8888  -> svc/sunmao-frontend:80   (前端与 /api 代理)
      - 127.0.0.1:18088 -> svc/sunmao-server:8080   (后端 API 直连)
#>
param(
    [int]$WebPort = 8888,
    [int]$ApiPort = 18088,
    [string]$Namespace = 'sunmao',
    [string]$FrontendService = 'sunmao-frontend',
    [string]$ServerService = 'sunmao-server',
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'
$Host.UI.RawUI.WindowTitle = "SunMao CCE Port-Forward ($WebPort -> $FrontendService:80, $ApiPort -> $ServerService:8080)"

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
Write-Host "  SunMao CCE 本地端口映射（前后端分离）" -ForegroundColor Cyan
Write-Host "==================================================" -ForegroundColor Cyan
Write-Host "  工作目录  : $RepoRoot"
Write-Host "  KubeConfig: $KubeConfig"
Write-Host "  Kubectl   : $Kubectl"
Write-Host "  命名空间  : $Namespace"
Write-Host "  前端映射  : http://127.0.0.1:$WebPort -> svc/${FrontendService}:80" -ForegroundColor Green
Write-Host "  后端健康  : http://127.0.0.1:$ApiPort/readyz -> svc/${ServerService}:8080" -ForegroundColor Green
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

function Start-ForwardChild {
    param([string]$ServiceName, [string]$PortMapping)
    $argsList = @('--kubeconfig', $KubeConfig, '-n', $Namespace, 'port-forward', '--address', '127.0.0.1', "svc/$ServiceName", $PortMapping)
    return Start-Process -FilePath $Kubectl -ArgumentList $argsList -NoNewWindow -PassThru
}

Write-Host "正在启动双 Service 端口转发（断线将每 2 秒自动重连，按 Ctrl+C 停止）..." -ForegroundColor Yellow
Write-Host ""

$webProc = $null
$apiProc = $null

try {
    while ($true) {
        if (-not $webProc -or $webProc.HasExited) {
            $ts = Get-Date -Format 'yyyy-MM-dd HH:mm:ss'
            Write-Host "[$ts] 启动前端端口转发 svc/$FrontendService (${WebPort}:80)..." -ForegroundColor DarkGray
            $webProc = Start-ForwardChild -ServiceName $FrontendService -PortMapping "${WebPort}:80"
        }
        if (-not $apiProc -or $apiProc.HasExited) {
            $ts = Get-Date -Format 'yyyy-MM-dd HH:mm:ss'
            Write-Host "[$ts] 启动后端端口转发 svc/$ServerService (${ApiPort}:8080)..." -ForegroundColor DarkGray
            $apiProc = Start-ForwardChild -ServiceName $ServerService -PortMapping "${ApiPort}:8080"
        }
        Start-Sleep -Seconds 2
    }
} finally {
    foreach ($proc in @($webProc, $apiProc)) {
        if ($proc -and -not $proc.HasExited) {
            Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
        }
    }
}
