# Ephemeris（星历）用户手册

## 1. 快速开始

Ephemeris 由后台守护进程 `ephemerisd`、命令行工具 `ephemeris-cli` 以及 Windows 原生桌面控制台 `apps/windows-client` 组成，采用前后台解耦架构：

- **自动托管**：打开 Windows 桌面控制台时会自动连接或拉起后台 `ephemerisd --managed`。
- **静默驻留**：关闭窗口可选择「最小化到托盘」或「退出 GUI，后台守护进程继续按 Cron 定时巡检与挂机」，断开 GUI 时自动关闭共享内存预览拷贝（0 预览开销）。
- **紧急熔断**：任何时刻在 Windows 任意窗口按下全局热键 **`F12`**（或执行 `ephemeris-cli panic-stop`），将瞬间冻结所有并发会话的触控注入并撤销全部未用 `Quota Token`。

## 2. 三通道设备接入配置

| 通道 | 设备 URI 示例 | 推荐挂机方式 |
| :--- | :--- | :--- |
| **MuMu 模拟器 12** | `mumu12://0` | `nemu_ipc` 共享内存直采（`< 8ms`），支持窗口最小化完全后台静默挂机 |
| **雷电模拟器 9** | `ldplayer9://0` | `ldconsole list2` 发现 + Windows `WGC` 抓窗（`< 12ms`），请保持窗口**置于其他窗口后方而非最小化** |
| **Android 手机直连** | `adb://<serial>` | 免 Root / 免装 APK，自动推送微型 `scrcpy-server` 至 `/data/local/tmp`，自动剥离 `20:9`/`21:9` 蓝边 |

## 3. 两级安全自动化与 Dry-Run 演习模式

1. **首次使用建议开启 Dry-Run 模式**：
   - 所有批量选卡、拖拽降级检测与最终确认弹窗 `1:1` 缩略图复核均按实机逻辑完整执行，但在最后一步「确定/执行」按钮前自动停驻并记录审计截图，绝不消耗任何卡牌。
2. **一级低阶全自动**：
   - 从者防溢出精准喂种火（含同职阶 `1.2x` 加成与大成功/极大成功防溢出分段）+ 普通素材自动灵基再临；
   - `1★~3★` 常规从者自动升至 `NP5`（硬保护友情池稀有从者）；
   - `1★~2★` 低星礼装自动上锁并搓 `Lv.50/55` 小丸子（成品保持锁定入库，永不碰解锁红线）；
   - `3★` 非千里眼普通礼装按开关分流喂丸子或卖绿方；铜银种火清仓（硬保护礼装经验卡、默认保留金种火）。
3. **二级高阶显式二次确认**：
   - `4★/5★` 从者宝具强化、礼装满破、满宝/满破溢出变还、圣杯/传承结晶/金芙芙操作**绝不静默执行**；
   - 必须先完成【现行所持 + 灵基保管室】双仓新鲜度盘点，在「高阶审阅」页查看双仓依据并主动点击二次确认签发 15 分钟一次性 `Quota Token` 后方可执行；
   - 活动赠送/巡灵 `0` 金方 `4★` 从者、羁绊/情人节/纪念礼装、千里眼未来 12 个月活动加成礼装均自动排除；`5★` 礼装默认全局只读保护，仅放行用户显式勾选的单卡白名单。

## 4. 常用 CLI 命令

```bash
ephemeris-cli status
ephemeris-cli devices
ephemeris-cli capture --device mumu12://0 --out live-capture.png
ephemeris-cli inspect --device mumu12://0 --pack assets/fgo-cn-latest.ephpack --out-overlay debug.png
ephemeris-cli pack-info assets/fgo-cn-latest.ephpack
ephemeris-cli adb qr-pair
ephemeris-cli adb scan
ephemeris-cli adb pair <ip:pair_port> <6位配对码>
ephemeris-cli adb connect <ip:port>
ephemeris-cli adb tcpip --port 5555
ephemeris-cli adb disconnect
ephemeris-cli start --account acc-main --device mumu12://0 --task fgo-inventory-scanner --dry-run
ephemeris-cli stop <session_id>
ephemeris-cli panic-stop --reason manual_check
ephemeris-cli assets rebuild --game game-fgo-cn --mode local_builder
```
