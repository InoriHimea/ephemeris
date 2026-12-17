# MementoMori（國際服・繁體中文・MuMu 12）收菜試運行規格書

> 對應規劃項：`FEAT-V2-03` / `T5-03` · 遊戲 ID：`game-mementomori` · 日常插件 ID：`mm-daily-routine`

## 1. 目標環境與範圍（Phase 1 試運行）
- **目標平台**：MuMu 12 模擬器（`mumu12://0`，橫屏 `1920x1080` 16:9，Android 包名 `jp.boi.mementomori.android`）。
- **區服與語系**：國際服（Global / Asia）、繁體中文（`zh-TW`）、單 World 處理（`world_id: null`，已預留欄位支援後續多 World 切換）。
- **核心設計原則**：
  1. **只走官方客戶端 + 純視覺只讀 + 擬人化輸入**：絕不接觸帳號引繼碼、`ClientKey` 或伺服器協議封包。
  2. **零花鑽強制護欄（`allow_diamond_spend = false`）**：所有可能切換為鑽石收費的按鈕（高速戰鬥、公會討伐掃蕩、無窮之塔掃蕩、競技場挑戰）點擊前均即時截幀執行 `core-vision::detect_diamond_icon_in_rect`，發現鑽石圖標立即跳過。
  3. **禁區硬攔截（`forbidden_zones`）**：抽卡入口與頂部儲值區列為硬禁區，規劃階段與點擊前偏移（jitter）後皆雙重校驗。
  4. **未標定 Fail-Closed**：錨點配置 `~/.ephemeris/mm_anchors.json` 預設 `calibrated = false`，在完成實機截圖校對前僅允許 Dry-Run 試運行與截屏診斷，預設拒絕實機點擊。

## 2. 9 項 Tier-1 無損收菜階段（固定安全順序）
1. `auto_battle_claim`：冒險・自動戰鬥離線獎勵領取
2. `free_fast_battle`：冒險・每日免費高速戰鬥（次數上限 `1`，掛載鑽石守衛）
3. `gift_box_claim`：禮物箱・一鍵領取
4. `friend_points`：好友點數・一鍵送禮與領取
5. `guild_checkin_and_raid`：公會每日簽到與公會討伐免費掃蕩
6. `fountain_of_prayers`：試煉・祈願之泉一鍵領取與派遣（絕不花鑽刷新）
7. `tower_of_infinity_sweep`：試煉・無窮之塔免費掃蕩（上限 `≤3`）
8. `battle_league_free`：試煉・競技場免費挑戰（選最底對手 + 跳過戰鬥，上限 `≤5`）
9. `daily_missions_claim`：每日/每週任務獎勵一鍵領取（最後結算）

## 3. 首次實機標定與試運行步驟（Windows + MuMu 12）
1. 在 MuMu 12（橫屏 `1920x1080`）啟動《MementoMori》並停在主頁大廳。
2. 執行一鍵截圖採集腳本採集實機標定幀：
   ```powershell
   .\capture-mm-calib.ps1 -Device mumu12://0
   ```
3. 檢視生成的 `mm-calib\01_lobby_anchors_overlay.png`，或在客戶端「**MM 收菜**」頁點擊「**實機截屏診斷（紅點 & 錨點疊加圖）**」，確認藍/綠/紅框是否對齊按鈕。
4. 如需調整座標，可直接編輯 `~/.ephemeris/mm_anchors.json`、使用 CLI `ephemeris-cli mm anchors set <key> <x> <y> <w> <h>` 或在客戶端「錨點標定 / JSON」視窗修改並將 `calibrated` 設為 `true`。
5. 先執行 Dry-Run 試運行驗證流程與紅點偵測：
   ```powershell
   .\ephemeris-cli.exe mm harvest --device mumu12://0
   ```
6. 確認無誤後，在客戶端或 CLI 加上 `--live` 執行單階段或全套實機收菜試運行（按 `F12` 可隨時急停）：
   ```powershell
   .\ephemeris-cli.exe mm harvest --device mumu12://0 --task auto_battle_claim --task gift_box_claim --live
   ```
