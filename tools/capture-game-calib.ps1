<#
.SYNOPSIS
    Ephemeris — 跨遊戲統一 1920x1080 標定截圖採集與座標捕獲輔助工具
.DESCRIPTION
    引導在 MuMu 12 / Android 裝置上依序抓取標準 1920x1080 截圖（自動綁定對應遊戲虛擬屏），
    同步匯出目前的 *_anchors.json，並自動開啟 `coord-picker.html` 可視化座標捕獲工具進行框選更新。
.EXAMPLE
    .\capture-game-calib.ps1 -Game pcr -Device "mumu12://0"
    .\capture-game-calib.ps1 -Game mm  -Device "mumu12://0"
    .\capture-game-calib.ps1 -Game fgo -Device "mumu12://0"
#>
param(
    [ValidateSet("pcr", "mm", "fgo", "custom")]
    [string]$Game = "pcr",
    [string]$Device = "mumu12://0",
    [string]$OutDir = "",
    [switch]$NoOpenPicker
)

$ErrorActionPreference = "Stop"
$CliExe = Join-Path $PSScriptRoot "ephemeris-cli.exe"
if (-not (Test-Path $CliExe)) {
    throw "找不到 $CliExe，請在解壓後的 Ephemeris 目錄內執行本腳本。"
}

if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $PSScriptRoot ("calib-" + $Game)
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$shots = switch ($Game) {
    "pcr" {
        @(
            @{ file = "01_home.png";           tip = "【主頁面】看得到底部 7 頁籤導航欄 + 右側禮物箱/任務/戰隊" },
            @{ file = "02_guildhouse.png";     tip = "【公會小屋】看得到右下角「全部收取」按鈕" },
            @{ file = "03_clan.png";           tip = "【戰隊大廳】看得到「成員資訊」按鈕" },
            @{ file = "04_clan_members.png";   tip = "【戰隊成員列表】看得到「讚」按鈕" },
            @{ file = "05_quest_hub.png";      tip = "【冒險總覽】看得到探索/調查/地下城/雙競技場入口" },
            @{ file = "06_grotto.png";         tip = "【探索選單】看得到經驗值關卡與瑪那關卡" },
            @{ file = "07_grotto_stage.png";   tip = "【探索關卡詳情】點開最高已通關關卡，看得到免費掃蕩按鈕" },
            @{ file = "08_research.png";       tip = "【調查選單】看得到聖跡調查與神殿調查" },
            @{ file = "09_dungeon.png";        tip = "【地下城】看得到已通關地下城卡片與一鍵跳過按鈕" },
            @{ file = "10_arena.png";          tip = "【戰鬥/公主競技場】看得到「領取時間報酬」按鈕" },
            @{ file = "11_missions.png";       tip = "【任務視窗】看得到「全部領取」按鈕" },
            @{ file = "12_present_box.png";    tip = "【禮物箱視窗】看得到「全部領取」按鈕" }
        )
    }
    "mm" {
        @(
            @{ file = "01_lobby.png";          tip = "【主頁大廳】看得到底部導航欄 + 右側任務/禮物箱/好友" },
            @{ file = "02_adventure.png";      tip = "【冒險】看得到自動戰鬥寶箱與高速戰鬥入口" },
            @{ file = "03_fast_battle.png";    tip = "【高速戰鬥彈窗】保留免費/花鑽按鈕畫面，不要點執行" },
            @{ file = "04_gift_box.png";       tip = "【禮物箱彈窗】看得到一鍵領取按鈕" },
            @{ file = "05_friends.png";        tip = "【好友彈窗】看得到一鍵送禮/領取按鈕" },
            @{ file = "06_guild.png";          tip = "【公會大廳】看得到公會簽到與公會討伐入口" },
            @{ file = "07_guild_raid.png";     tip = "【公會討伐】看得到掃蕩/挑戰按鈕" },
            @{ file = "08_trials.png";         tip = "【試煉總覽】看得到祈願之泉/無窮之塔/競技場入口" },
            @{ file = "09_fountain.png";       tip = "【祈願之泉】看得到一鍵領取與一鍵派遣按鈕" },
            @{ file = "10_missions.png";       tip = "【任務彈窗】看得到每日任務一鍵領取按鈕" }
        )
    }
    "fgo" {
        @(
            @{ file = "01_home.png";           tip = "【主界面】看得到右下「菜单」按钮" },
            @{ file = "02_inventory.png";      tip = "【灵基一览】看得到卡牌网格与筛选按钮" },
            @{ file = "03_shop_sell.png";      tip = "【灵基变还】看得到从者/礼装/纹章页签与网格" },
            @{ file = "04_present_box.png";    tip = "【礼物箱】看得到筛选与领取按钮" }
        )
    }
    default {
        @(
            @{ file = "01_screen.png";         tip = "【自定義畫面 1】切換到目標畫面後按 Enter 抓圖" },
            @{ file = "02_screen.png";         tip = "【自定義畫面 2】切換到下一個畫面（輸入 q 可提前結束）" },
            @{ file = "03_screen.png";         tip = "【自定義畫面 3】切換到下一個畫面（輸入 q 可提前結束）" }
        )
    }
}

Write-Host "=== Ephemeris 統一座標標定採集工具 (game=$Game) ===" -ForegroundColor Cyan
Write-Host "裝置: $Device | 輸出目錄: $OutDir" -ForegroundColor Gray
Write-Host "操作: Enter 抓圖 | s 跳過本張 | q 提前結束並打開座標捕獲工具" -ForegroundColor Yellow

$captured = @()
foreach ($s in $shots) {
    $ans = Read-Host "`n[$($s.file)] $($s.tip)"
    if ($ans -eq "q" -or $ans -eq "Q") { break }
    if ($ans -eq "s" -or $ans -eq "S") {
        Write-Host "已跳過 $($s.file)" -ForegroundColor DarkGray
        continue
    }
    $outPath = Join-Path $OutDir $s.file
    $argsList = @("capture", "--device", $Device, "--normalize-1080p", "--out", $outPath)
    if ($Game -ne "custom") {
        $argsList += @("--game", $Game)
    }
    & $CliExe @argsList
    if ($LASTEXITCODE -eq 0) {
        $captured += $outPath
        Write-Host "✔ 已保存: $outPath" -ForegroundColor Green
    } else {
        Write-Host "✘ 抓圖失敗，請確認 ephemerisd 已啟動且遊戲處於運行狀態" -ForegroundColor Red
    }
}

# Export current anchors JSON for convenient editing in coord-picker.html
if ($Game -eq "pcr" -or $Game -eq "mm") {
    $jsonOut = Join-Path $OutDir ("current_" + $Game + "_anchors.json")
    try {
        $raw = & $CliExe $Game "anchors" "show" "--json"
        if ($LASTEXITCODE -eq 0 -and $raw) {
            $parsed = $raw | ConvertFrom-Json
            if ($parsed.profile_json) {
                $parsed.profile_json | ConvertTo-Json -Depth 10 | Out-File -Encoding utf8 $jsonOut
                Write-Host "`n✔ 已匯出目前錨點配置: $jsonOut" -ForegroundColor Cyan
            }
        }
    } catch {
        Write-Host "提示: 無法自動匯出目前錨點（ephemerisd 可能未啟動），可直接在網頁工具內使用內建模板。" -ForegroundColor DarkYellow
    }
}

Write-Host "`n本次共採集 $($captured.Count) 張 1920x1080 截圖，目錄: $OutDir" -ForegroundColor Green

$pickerPath = Join-Path $PSScriptRoot "coord-picker.html"
if (-not $NoOpenPicker -and (Test-Path $pickerPath)) {
    Write-Host "正在開啟可視化座標捕獲工具: $pickerPath" -ForegroundColor Cyan
    Start-Process $pickerPath
}
