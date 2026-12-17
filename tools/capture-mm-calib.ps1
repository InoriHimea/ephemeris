<#
.SYNOPSIS
    Ephemeris — MementoMori（國際服・繁體中文・MuMu 12）實機標定截圖一鍵採集工具
.DESCRIPTION
    引導在 MuMu 12（1920x1080 橫屏）上依序抓取 10 張標準 1920x1080 截圖，並自動對首張主頁截圖
    執行 `ephemeris-cli mm inspect` 輸出紅點與錨點疊加圖，便於精準標定 ~/.ephemeris/mm_anchors.json。
.EXAMPLE
    .\capture-mm-calib.ps1 -Device "mumu12://0"
#>
param(
    [string]$Device = "mumu12://0",
    [string]$OutDir = ".\mm-calib"
)

$ErrorActionPreference = "Stop"
$CliExe = Join-Path $PSScriptRoot "ephemeris-cli.exe"
if (-not (Test-Path $CliExe)) {
    throw "找不到 $CliExe，請在解壓後的 Ephemeris 目錄內執行本腳本。"
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$shots = @(
    @{ file = "01_lobby.png";          tip = "請切到【主頁大廳】（看得到底部導航欄 + 右側任務/禮物箱/好友）" },
    @{ file = "02_adventure.png";      tip = "請進入【冒險】頁面（看得到自動戰鬥寶箱與高速戰鬥按鈕）" },
    @{ file = "03_fast_battle.png";    tip = "請點開【高速戰鬥】彈窗（注意保留免費/花鑽按鈕畫面，不要點執行）" },
    @{ file = "04_gift_box.png";       tip = "請回到主頁並點開【禮物箱】彈窗（看得到一鍵領取按鈕）" },
    @{ file = "05_friends.png";        tip = "請點開【好友】彈窗（看得到一鍵送禮/領取按鈕）" },
    @{ file = "06_guild.png";          tip = "請進入【公會】大廳（看得到公會簽到與公會討伐入口）" },
    @{ file = "07_guild_raid.png";     tip = "請進入【公會討伐】頁面（看得到掃蕩/挑戰按鈕）" },
    @{ file = "08_trials.png";         tip = "請進入【試煉】總覽頁面（看得到祈願之泉/無窮之塔/競技場卡片）" },
    @{ file = "09_fountain.png";       tip = "請進入【祈願之泉】頁面（看得到一鍵領取與一鍵派遣按鈕）" },
    @{ file = "10_missions.png";       tip = "請回到主頁並點開【任務】彈窗（看得到每日任務一鍵領取按鈕）" }
)

Write-Host "=== MementoMori (Global / zh-TW / MuMu 12) 1920x1080 標定截圖採集 ===" -ForegroundColor Cyan
Write-Host "裝置: $Device | 輸出目錄: $OutDir" -ForegroundColor Gray
Write-Host "提示: 某個畫面暫時略過時，可輸入 s 後按 Enter 跳過。" -ForegroundColor Yellow

foreach ($s in $shots) {
    $ans = Read-Host "`n[$($s.file)] $($s.tip)，準備好後按 Enter 抓圖（輸入 s 跳過）"
    if ($ans -eq "s" -or $ans -eq "S") {
        Write-Host "已跳過 $($s.file)" -ForegroundColor DarkGray
        continue
    }
    $outFile = Join-Path $OutDir $s.file
    & $CliExe capture --device $Device --normalize-1080p --out $outFile
    Write-Host "已保存: $outFile" -ForegroundColor Green
}

$lobbyShot = Join-Path $OutDir "01_lobby.png"
if (Test-Path $lobbyShot) {
    $overlayPath = Join-Path $OutDir "01_lobby_anchors_overlay.png"
    Write-Host "`n正在對 01_lobby.png 生成預設錨點與紅點檢測疊加圖..." -ForegroundColor Cyan
    & $CliExe mm inspect --image $lobbyShot --out-overlay $overlayPath
    Write-Host "請檢查疊加圖 $overlayPath 確認各按鈕框是否對準！" -ForegroundColor Green
}

Write-Host "`n採集完成！你可以直接將 $OutDir 資料夾內的截圖發給 AI 進行一鍵精準標定，或透過客戶端【MementoMori】頁面的 AI 輔助標定更新 mm_anchors.json。" -ForegroundColor Cyan
