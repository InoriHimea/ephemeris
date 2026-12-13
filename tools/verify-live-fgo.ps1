param(
    [string]$Device = "",
    [string]$Pack = ""
)

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Continue"
$Root = Split-Path -Parent $MyInvocation.MyCommand.Path
$OutDir = Join-Path $Root "verify-output"
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$DaemonExe = Join-Path $Root "ephemerisd.exe"
$CliExe = Join-Path $Root "ephemeris-cli.exe"

Write-Host "============================================================" -ForegroundColor Cyan
Write-Host "  Ephemeris Windows 实机抓帧 / 视觉识别 / Dry-Run 一键验收脚本" -ForegroundColor Cyan
Write-Host "============================================================" -ForegroundColor Cyan
Write-Host ""

Write-Host "[1/6] 检查并启动后台守护进程 ephemerisd.exe..." -ForegroundColor Yellow
& $CliExe status *> $null
if ($LASTEXITCODE -ne 0) {
    Start-Process -FilePath $DaemonExe -ArgumentList "--dev-mode" -WindowStyle Minimized
    Start-Sleep -Seconds 2
}
& $CliExe status

Write-Host ""
Write-Host "[2/6] 校验内置 FGO 国服特征包 (.ephpack)..." -ForegroundColor Yellow
if ([string]::IsNullOrWhiteSpace($Pack)) {
    $DefaultPack = Join-Path $Root "assets\fgo-cn-latest.ephpack"
    if (Test-Path $DefaultPack) { $Pack = $DefaultPack }
}
if (-not [string]::IsNullOrWhiteSpace($Pack) -and (Test-Path $Pack)) {
    & $CliExe pack-info $Pack
} else {
    Write-Host "未找到本地 .ephpack，将仅执行抓帧与网格切分校验。" -ForegroundColor DarkYellow
}

Write-Host ""
Write-Host "[3/6] 枚举本机设备并自动选择目标..." -ForegroundColor Yellow
$DevicesJson = & $CliExe devices --json
$Devices = @()
try { $Devices = $DevicesJson | ConvertFrom-Json } catch {}
& $CliExe devices

if ([string]::IsNullOrWhiteSpace($Device)) {
    $RunningMumu = $Devices | Where-Object { $_.device_uri -like "mumu12://*" -and $_.is_running } | Select-Object -First 1
    $RunningAny = $Devices | Where-Object { $_.is_running } | Select-Object -First 1
    if ($null -ne $RunningMumu) {
        $Device = $RunningMumu.device_uri
    } elseif ($null -ne $RunningAny) {
        $Device = $RunningAny.device_uri
    }
}

if ([string]::IsNullOrWhiteSpace($Device)) {
    Write-Host "未检测到运行中的设备，请先启动 MuMu 12 / 雷电 9 或连上 Android 手机后重试。" -ForegroundColor Red
    Read-Host "按回车键退出"
    exit 1
}
Write-Host "已选中实机目标：$Device" -ForegroundColor Green

Write-Host ""
Write-Host "[4/6] 实机抓帧测试 (device.capture)..." -ForegroundColor Yellow
$CapturePng = Join-Path $OutDir "live-capture.png"
& $CliExe capture --device $Device --out $CapturePng

Write-Host ""
Write-Host "[5/6] 实机网格切分 + 特征匹配 + 叠加调试框 (vision.inspect)..." -ForegroundColor Yellow
$OverlayPng = Join-Path $OutDir "live-inspect-overlay.png"
$ReportJson = Join-Path $OutDir "verify-report.json"
$InspectArgs = @("inspect", "--device", $Device, "--out-overlay", $OverlayPng)
if (-not [string]::IsNullOrWhiteSpace($Pack) -and (Test-Path $Pack)) {
    $InspectArgs += @("--pack", $Pack)
}
& $CliExe @InspectArgs
& $CliExe @InspectArgs --json | Out-File -FilePath $ReportJson -Encoding utf8

Write-Host ""
Write-Host "[6/6] 实机 Dry-Run 会话与全局急停冒烟..." -ForegroundColor Yellow
& $CliExe start --account acc-main --device $Device --task fgo-inventory-scanner --dry-run
Start-Sleep -Seconds 2
& $CliExe status
& $CliExe panic-stop --reason verify_live_fgo_done

Write-Host ""
Write-Host "============================================================" -ForegroundColor Green
Write-Host "验收完成！输出文件位于：$OutDir" -ForegroundColor Green
Write-Host "  1. 原始截图：live-capture.png"
Write-Host "  2. 识别框叠加图：live-inspect-overlay.png（绿=识别未锁 / 黄=锁定保护 / 红=未知拒动）"
Write-Host "  3. 完整结构化报告：verify-report.json"
Write-Host ""
Write-Host "进阶常用命令：" -ForegroundColor Cyan
Write-Host "  - 双击运行桌面 GUI：.\ephemeris_windows_client.exe"
Write-Host "  - 只读全自动翻页盘点并导出 CSV/JSON："
Write-Host "    .\ephemeris-cli.exe scan --account acc-main --device $Device --scroll --out-csv verify-output\box.csv --out-json verify-output\box.json"
Write-Host "============================================================" -ForegroundColor Green
Read-Host "按回车键退出"
