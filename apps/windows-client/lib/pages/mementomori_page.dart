import 'dart:convert';
import 'dart:io';
import 'package:flutter/material.dart';
import '../models/ephemeris_models.dart';
import '../services/daemon_service.dart';
import '../widgets/roi_overlay.dart';

class _MmTaskMeta {
  final String id;
  final String title;
  final String subtitle;

  const _MmTaskMeta(this.id, this.title, this.subtitle);
}

const List<_MmTaskMeta> _mmDailyTasks = [
  _MmTaskMeta('auto_battle_claim', '冒險・自動戰鬥領獎', '領取離線收益寶箱，防止滿 24h 溢出'),
  _MmTaskMeta('free_fast_battle', '冒險・免費高速戰鬥', '上限 1 次，掛載鑽石圖標阻斷守衛'),
  _MmTaskMeta('gift_box_claim', '禮物箱・一鍵領取', '領取營運補償與每日郵件獎勵'),
  _MmTaskMeta('monthly_signin_claim', '主頁・每月簽到獎勵', '開啟大廳「簽到獎勵」領取當日（金色按鈕才點）'),
  _MmTaskMeta('event_signin_claim', '主頁・活動簽到獎勵', '開啟大廳「活動簽到獎勵」領取（活動結束時自動跳過）'),
  _MmTaskMeta('world_reward_claim', '主頁・世界獎勵領取', '逐檔領取已達成的世界獎勵（最多 3 檔）'),
  _MmTaskMeta('friend_points', '好友點數・一鍵收發', '一鍵送出與領取友情點數'),
  _MmTaskMeta('guild_checkin_and_raid', '公會・簽到與討伐掃蕩', '每日公會簽到與免費公會討伐掃蕩'),
  _MmTaskMeta('fountain_of_prayers', '試煉・祈願之泉收派', '一鍵領取已完成遠征並派遣現有委託'),
  _MmTaskMeta('tower_of_infinity_sweep', '試煉・無窮之塔掃蕩', '每日免費掃蕩（上限 ≤3 次，零花鑽）'),
  _MmTaskMeta('time_cave_skip', '試煉・時空洞窟跳過', '用沙漏跳過第一、二層（免費；不進第三層、不購買神秘攤販）'),
  _MmTaskMeta('stage_sweep', '冒險・主線關卡掃蕩', '掃蕩下一個主線節點（免費次數，不買次數）'),
  _MmTaskMeta('battle_league_free', '試煉・競技場免費挑戰', '選擇底層對手並跳過戰鬥（上限 ≤5 次）'),
  _MmTaskMeta('daily_missions_claim', '任務・每日獎勵一鍵領取', '末段結算本日收菜達成的活躍度獎勵'),
  _MmTaskMeta('red_dot_explore', '紅點探索・逐入口檢查', '點開亮紅點的入口（含未知入口），有免費「領取/掃蕩」就領，見鑽石價格即關閉'),
];

class MementoMoriPage extends StatefulWidget {
  final DaemonService daemon;

  const MementoMoriPage({super.key, required this.daemon});

  @override
  State<MementoMoriPage> createState() => _MementoMoriPageState();
}

class _MementoMoriPageState extends State<MementoMoriPage> {
  final Set<String> _selectedTasks = _mmDailyTasks.map((t) => t.id).toSet();
  bool _dryRun = true;
  bool _onlyRedDot = false;
  bool _allowUncalibratedOverride = false;
  bool _showRoi = true;
  int _maxTowerSweeps = 3;
  int _maxArenaBattles = 5;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (widget.daemon.connected && widget.daemon.mmAnchors == null) {
        widget.daemon.refreshMmAnchors();
      }
    });
  }

  Future<void> _confirmAndRunLive(String deviceUri) async {
    final calibrated = widget.daemon.mmAnchors?.calibrated ?? false;
    final proceed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('確認在 MuMu 12 上執行實機收菜？'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text('目標裝置：$deviceUri（國際服・繁體中文・單服）'),
            Text('已選階段：${_selectedTasks.length} / ${_mmDailyTasks.length} 項'),
            const SizedBox(height: 8),
            const Text(
              '安全護欄：已強制鎖定「零花鑽模式」與「抽卡/儲值禁區攔截」，按 F12 可隨時急停。',
              style: TextStyle(fontSize: 12),
            ),
            if (!calibrated) ...[
              const SizedBox(height: 8),
              Text(
                _allowUncalibratedOverride
                    ? '注意：目前錨點尚未標定，但已勾選允許未標定試運行，請全程盯緊模擬器畫面！'
                    : '注意：目前錨點狀態為「未標定」，守護進程會 Fail-Closed 拒絕實機點擊，請先截屏校對並標記已標定。',
                style: TextStyle(
                  fontSize: 12,
                  color: Colors.orange.shade800,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ],
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: const Text('取消'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, true),
            child: const Text('確認實機執行'),
          ),
        ],
      ),
    );
    if (proceed == true) {
      await widget.daemon.runMementoMoriHarvest(
        deviceUri: deviceUri,
        tasks: _selectedTasks.toList(),
        dryRun: false,
        onlyWhenRedDotPresent: _onlyRedDot,
        allowUncalibratedLive: _allowUncalibratedOverride,
        maxTowerSweeps: _maxTowerSweeps,
        maxArenaBattles: _maxArenaBattles,
      );
    }
  }

  Future<void> _showAnchorEditorDialog() async {
    final current =
        widget.daemon.mmAnchors ?? await widget.daemon.refreshMmAnchors();
    if (!mounted || current == null) return;

    final encoder = const JsonEncoder.withIndent('  ');
    final ctrl =
        TextEditingController(text: encoder.convert(current.profileJson));
    bool markCalibrated = current.calibrated;

    await showDialog<void>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setDialogState) => AlertDialog(
          title: const Text('MementoMori 1920x1080 錨點標定配置'),
          content: SizedBox(
            width: 680,
            height: 480,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  '配置檔案：${current.configPath}',
                  style: const TextStyle(fontSize: 12, color: Colors.black54),
                ),
                const SizedBox(height: 6),
                SwitchListTile(
                  dense: true,
                  contentPadding: EdgeInsets.zero,
                  title: const Text('已確認實機截圖與錨點框對齊（calibrated）'),
                  subtitle: const Text('未標定狀態下預設只允許 Dry-Run 預演，避免誤點'),
                  value: markCalibrated,
                  onChanged: (v) {
                    setDialogState(() {
                      markCalibrated = v;
                      try {
                        final parsed =
                            jsonDecode(ctrl.text) as Map<String, dynamic>;
                        parsed['calibrated'] = v;
                        ctrl.text = encoder.convert(parsed);
                      } catch (_) {}
                    });
                  },
                ),
                const SizedBox(height: 6),
                Expanded(
                  child: TextField(
                    controller: ctrl,
                    maxLines: null,
                    expands: true,
                    style:
                        const TextStyle(fontFamily: 'Consolas', fontSize: 12),
                    decoration: const InputDecoration(
                      border: OutlineInputBorder(),
                      labelText: 'mm_anchors.json',
                    ),
                  ),
                ),
              ],
            ),
          ),
          actions: [
            TextButton(
              onPressed: () async {
                final ok = await widget.daemon.resetMmAnchors();
                if (ok && ctx.mounted) Navigator.pop(ctx);
              },
              child: const Text('重置預設模板'),
            ),
            TextButton(
              onPressed: () => Navigator.pop(ctx),
              child: const Text('取消'),
            ),
            FilledButton(
              onPressed: () async {
                try {
                  final parsed =
                      jsonDecode(ctrl.text) as Map<String, dynamic>;
                  parsed['calibrated'] = markCalibrated;
                  final ok = await widget.daemon.saveMmAnchors(parsed);
                  if (ok && ctx.mounted) Navigator.pop(ctx);
                } catch (e) {
                  if (ctx.mounted) {
                    ScaffoldMessenger.of(ctx).showSnackBar(
                      SnackBar(content: Text('JSON 格式錯誤：$e')),
                    );
                  }
                }
              },
              child: const Text('驗證並儲存'),
            ),
          ],
        ),
      ),
    );
    ctrl.dispose();
  }

  /// Things the run could not do by itself, each with the screenshot that shows which one.
  Widget _buildNotices(BuildContext context, MmDailyHarvestResultModel result) {
    final notices = [for (final s in result.stages) ...s.notices];
    if (notices.isEmpty) return const SizedBox.shrink();
    return Container(
      margin: const EdgeInsets.only(bottom: 8),
      padding: const EdgeInsets.all(8),
      constraints: const BoxConstraints(maxHeight: 240),
      decoration: BoxDecoration(
        color: Colors.amber.shade50,
        border: Border.all(color: Colors.amber.shade700),
        borderRadius: BorderRadius.circular(6),
      ),
      child: ListView(
        shrinkWrap: true,
        children: [
          for (final n in notices)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 4),
              child: Row(
                children: [
                  Icon(Icons.warning_amber_rounded,
                      color: Colors.amber.shade800, size: 18),
                  const SizedBox(width: 6),
                  Expanded(
                    child:
                        Text(n.message, style: const TextStyle(fontSize: 12)),
                  ),
                  if (n.screenshotPath != null &&
                      File(n.screenshotPath!).existsSync()) ...[
                    const SizedBox(width: 8),
                    InkWell(
                      onTap: () => _showScreenshot(context, n.screenshotPath!),
                      child: Image.file(
                        File(n.screenshotPath!),
                        width: 160,
                        height: 90,
                        fit: BoxFit.cover,
                      ),
                    ),
                  ],
                ],
              ),
            ),
        ],
      ),
    );
  }

  void _showScreenshot(BuildContext context, String path) {
    showDialog<void>(
      context: context,
      builder: (ctx) => Dialog(
        child: InteractiveViewer(
          child: Image.file(File(path), fit: BoxFit.contain),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final d = widget.daemon;
    final devices = d.devices;
    final activeDevice = d.selectedDeviceUri ??
        (devices.isNotEmpty ? devices.first.deviceUri : 'mumu12://0');
    final anchors = d.mmAnchors;
    final inspect = d.lastMmInspect;
    final harvest = d.lastMmHarvest;
    // A running harvest mirrors its own frames. Otherwise show the latest
    // diagnosis, falling back to the frame a harvest captured before its first
    // tap (that one has its boxes baked in).
    final live = d.mmLiveFrame;
    final rawPath = inspect?.rawImagePath;
    final hasRaw = rawPath != null && File(rawPath).existsSync();
    final previewPath = hasRaw ? rawPath : harvest?.beforeOverlayPath;
    final boxes = live?.boxes ?? (hasRaw ? inspect!.boxes : const <RoiBoxModel>[]);
    final Offset? lastTap = (live?.lastTapX != null && live?.lastTapY != null)
        ? Offset(live!.lastTapX!, live.lastTapY!)
        : null;
    final redDotKeys =
        live?.activeRedDotKeys ?? inspect?.activeRedDotKeys ?? const <String>[];
    final hasPreview = (live != null && d.mmLiveBytes != null) ||
        (previewPath != null && File(previewPath).existsSync());

    return Padding(
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Wrap(
            spacing: 10,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              Text(
                'MementoMori 收菜試運行控制台',
                style: Theme.of(context).textTheme.headlineSmall,
              ),
              const Chip(
                avatar: Icon(Icons.public, size: 16),
                label: Text('國際服 · 繁體中文 · 單服 · MuMu 12 (16:9)'),
              ),
              Chip(
                avatar: Icon(
                  (anchors?.calibrated ?? false)
                      ? Icons.verified
                      : Icons.tune,
                  size: 16,
                  color: (anchors?.calibrated ?? false)
                      ? Colors.green.shade700
                      : Colors.orange.shade800,
                ),
                label: Text(
                  (anchors?.calibrated ?? false)
                      ? '錨點已標定 (${anchors!.anchorCount} 項)'
                      : '錨點未標定（安全預設僅 Dry-Run）',
                ),
              ),
              const Chip(
                avatar: Icon(Icons.shield_outlined, size: 16),
                label: Text('零花鑽保護：強制開啟'),
              ),
              FilledButton.tonalIcon(
                style: FilledButton.styleFrom(
                  backgroundColor: Colors.red.shade700,
                  foregroundColor: Colors.white,
                ),
                onPressed: () => d.triggerGlobalPanicStop('MM_CONSOLE_STOP'),
                icon: const Icon(Icons.stop_circle_outlined, size: 18),
                label: const Text('全局急停 (F12)'),
              ),
            ],
          ),
          const SizedBox(height: 12),
          Card(
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Wrap(
                    spacing: 12,
                    runSpacing: 8,
                    crossAxisAlignment: WrapCrossAlignment.center,
                    children: [
                      SizedBox(
                        width: 260,
                        child: DropdownButtonFormField<String>(
                          value: devices.any((x) => x.deviceUri == activeDevice)
                              ? activeDevice
                              : null,
                          decoration: const InputDecoration(
                            labelText: 'MuMu 12 目標裝置',
                            isDense: true,
                            border: OutlineInputBorder(),
                          ),
                          hint: Text(activeDevice),
                          items: devices
                              .map((dev) => DropdownMenuItem<String>(
                                    value: dev.deviceUri,
                                    child: Text(
                                      '${dev.displayName} (${dev.deviceUri})',
                                      overflow: TextOverflow.ellipsis,
                                    ),
                                  ))
                              .toList(),
                          onChanged: (v) {
                            if (v != null) {
                              d.selectDevice(v);
                              d.refreshMmNow();
                            }
                          },
                        ),
                      ),
                      FilterChip(
                        selected: _dryRun,
                        label: const Text('Dry-Run 試運行（零點擊）'),
                        onSelected: (v) => setState(() => _dryRun = v),
                      ),
                      FilterChip(
                        selected: _onlyRedDot,
                        label: const Text('僅執行偵測到紅點的項目'),
                        onSelected: (v) => setState(() => _onlyRedDot = v),
                      ),
                      if (!(anchors?.calibrated ?? false) && !_dryRun)
                        FilterChip(
                          selected: _allowUncalibratedOverride,
                          label: const Text('允許未標定實機試跑'),
                          onSelected: (v) =>
                              setState(() => _allowUncalibratedOverride = v),
                        ),
                      OutlinedButton.icon(
                        onPressed: d.connected ? _showAnchorEditorDialog : null,
                        icon: const Icon(Icons.edit_location_alt_outlined,
                            size: 18),
                        label: const Text('錨點標定 / JSON'),
                      ),
                    ],
                  ),
                  const SizedBox(height: 10),
                  Wrap(
                    spacing: 8,
                    runSpacing: 6,
                    children: _mmDailyTasks.map((t) {
                      final selected = _selectedTasks.contains(t.id);
                      return Tooltip(
                        message: t.subtitle,
                        child: FilterChip(
                          selected: selected,
                          label: Text(t.title,
                              style: const TextStyle(fontSize: 12)),
                          onSelected: (v) {
                            setState(() {
                              if (v) {
                                _selectedTasks.add(t.id);
                              } else {
                                _selectedTasks.remove(t.id);
                              }
                            });
                          },
                        ),
                      );
                    }).toList(),
                  ),
                  const SizedBox(height: 12),
                  Wrap(
                    spacing: 10,
                    runSpacing: 8,
                    crossAxisAlignment: WrapCrossAlignment.center,
                    children: [
                      FilledButton.tonalIcon(
                        onPressed: (!d.connected || d.mmBusy)
                            ? null
                            : () =>
                                d.inspectMementoMori(deviceUri: activeDevice),
                        icon: const Icon(Icons.camera_alt_outlined, size: 18),
                        label: const Text('實機截屏診斷（紅點 & 錨點疊加圖）'),
                      ),
                      OutlinedButton.icon(
                        onPressed: (!d.connected || d.mmBusy)
                            ? null
                            : () async {
                                final path = await d.captureMementoMoriScreenshot(
                                    activeDevice);
                                if (context.mounted && path != null) {
                                  ScaffoldMessenger.of(context).showSnackBar(
                                    SnackBar(
                                      content: Text('已保存截图：$path'),
                                      duration: const Duration(seconds: 5),
                                    ),
                                  );
                                }
                              },
                        icon: const Icon(Icons.photo_camera_outlined, size: 18),
                        label: const Text('一键截图'),
                      ),
                      FilterChip(
                        visualDensity: VisualDensity.compact,
                        selected: d.mmAutoRefresh,
                        label: Text(
                          d.mmAutoRefresh
                              ? '定時刷新 ${d.mmRefreshIntervalSec}s'
                              : '定時刷新已關',
                          style: const TextStyle(fontSize: 12),
                        ),
                        onSelected: (v) => d.setMmAutoRefresh(v),
                      ),
                      DropdownButton<int>(
                        value: d.mmRefreshIntervalSec,
                        isDense: true,
                        underline: const SizedBox.shrink(),
                        items: const [2, 3, 5, 10, 30]
                            .map((sec) => DropdownMenuItem(
                                value: sec, child: Text('$sec 秒')))
                            .toList(),
                        onChanged: (sec) {
                          if (sec != null) {
                            d.setMmAutoRefresh(true, intervalSec: sec);
                          }
                        },
                      ),
                      FilledButton.icon(
                        onPressed:
                            (!d.connected || d.mmBusy || _selectedTasks.isEmpty)
                                ? null
                                : () {
                                    if (_dryRun) {
                                      d.runMementoMoriHarvest(
                                        deviceUri: activeDevice,
                                        tasks: _selectedTasks.toList(),
                                        dryRun: true,
                                        onlyWhenRedDotPresent: _onlyRedDot,
                                        maxTowerSweeps: _maxTowerSweeps,
                                        maxArenaBattles: _maxArenaBattles,
                                      );
                                    } else {
                                      _confirmAndRunLive(activeDevice);
                                    }
                                  },
                        icon: Icon(
                          _dryRun
                              ? Icons.play_circle_outline
                              : Icons.bolt_outlined,
                          size: 18,
                        ),
                        label: Text(
                          _dryRun ? '開始收菜試運行 (Dry-Run)' : '實機執行收菜（二次確認）',
                        ),
                      ),
                      SizedBox(
                        width: 130,
                        child: DropdownButtonFormField<int>(
                          value: _maxTowerSweeps,
                          decoration: const InputDecoration(
                            labelText: '無窮之塔掃蕩',
                            isDense: true,
                            border: OutlineInputBorder(),
                          ),
                          items: const [1, 2, 3]
                              .map((n) => DropdownMenuItem<int>(
                                    value: n,
                                    child: Text('$n 次'),
                                  ))
                              .toList(),
                          onChanged: (v) {
                            if (v != null) {
                              setState(() => _maxTowerSweeps = v);
                            }
                          },
                        ),
                      ),
                      SizedBox(
                        width: 130,
                        child: DropdownButtonFormField<int>(
                          value: _maxArenaBattles,
                          decoration: const InputDecoration(
                            labelText: '競技場免費次',
                            isDense: true,
                            border: OutlineInputBorder(),
                          ),
                          items: const [1, 2, 3, 4, 5]
                              .map((n) => DropdownMenuItem<int>(
                                    value: n,
                                    child: Text('$n 場'),
                                  ))
                              .toList(),
                          onChanged: (v) {
                            if (v != null) {
                              setState(() => _maxArenaBattles = v);
                            }
                          },
                        ),
                      ),
                      if (d.mmBusy)
                        const SizedBox(
                          width: 20,
                          height: 20,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        ),
                    ],
                  ),
                ],
              ),
            ),
          ),
          const SizedBox(height: 12),
          Expanded(
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Expanded(
                  flex: 6,
                  child: Card(
                    child: Padding(
                      padding: const EdgeInsets.all(12),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Row(
                            children: [
                              const Icon(Icons.crop_free, size: 18),
                              const SizedBox(width: 6),
                              const Expanded(
                                child: Text(
                                  '當前畫面熱區 / 紅點 / 禁區',
                                  overflow: TextOverflow.ellipsis,
                                  style: TextStyle(fontWeight: FontWeight.w600),
                                ),
                              ),
                              if (live != null || inspect != null)
                                Text(
                                  live != null
                                      ? '${live.screenLabelZhTw} · ${live.pct}% ${live.step}'
                                      : '${inspect!.screenLabelZhTw} · 紅點 ${inspect.activeRedDotKeys.length}',
                                  style: const TextStyle(
                                      fontSize: 12, color: Colors.black54),
                                ),
                              const SizedBox(width: 8),
                              FilterChip(
                                label: const Text('ROI 框'),
                                visualDensity: VisualDensity.compact,
                                selected: _showRoi,
                                onSelected: (v) => setState(() => _showRoi = v),
                              ),
                            ],
                          ),
                          const SizedBox(height: 8),
                          Expanded(
                            child: Container(
                              width: double.infinity,
                              decoration: BoxDecoration(
                                color: Colors.black87,
                                borderRadius: BorderRadius.circular(8),
                              ),
                              child: hasPreview
                                  ? ClipRRect(
                                      borderRadius: BorderRadius.circular(8),
                                      child: InteractiveViewer(
                                        child: Center(
                                          child: AspectRatio(
                                            aspectRatio: 16 / 9,
                                            child: Stack(
                                              fit: StackFit.expand,
                                              children: [
                                                if (live != null &&
                                                    d.mmLiveBytes != null)
                                                  Image.memory(
                                                    d.mmLiveBytes!,
                                                    fit: BoxFit.fill,
                                                    gaplessPlayback: true,
                                                  )
                                                else
                                                  Image.file(
                                                    File(previewPath!),
                                                    key: ValueKey(
                                                      '$previewPath-${File(previewPath).lastModifiedSync().millisecondsSinceEpoch}',
                                                    ),
                                                    fit: BoxFit.fill,
                                                    gaplessPlayback: true,
                                                  ),
                                                if (_showRoi)
                                                  CustomPaint(
                                                    painter: RoiOverlayPainter(
                                                        boxes,
                                                        lastTap: lastTap,
                                                        compact: true),
                                                  ),
                                              ],
                                            ),
                                          ),
                                        ),
                                      ),
                                    )
                                  : const Center(
                                      child: Text(
                                        '開啟「定時刷新」或點擊上方「實機截屏診斷」後，\n這裡顯示 MuMu 12 畫面與當前場景的熱區框。\n收菜進行中會自動推送實時畫面與點擊位置。',
                                        textAlign: TextAlign.center,
                                        style: TextStyle(color: Colors.white70),
                                      ),
                                    ),
                            ),
                          ),
                          if (_showRoi) ...[
                            const SizedBox(height: 6),
                            const Text(
                              '紅框 = 有紅點 · 淡紅塊 = 禁區（永不點擊） · 黃圈 = 上次點擊',
                              style: TextStyle(
                                  fontSize: 11, color: Colors.black54),
                            ),
                          ],
                          if (redDotKeys.isNotEmpty) ...[
                            const SizedBox(height: 8),
                            Wrap(
                              spacing: 6,
                              runSpacing: 4,
                              children: redDotKeys
                                  .map((k) => Chip(
                                        visualDensity: VisualDensity.compact,
                                        backgroundColor: Colors.red.shade50,
                                        label: Text('紅點: $k',
                                            style:
                                                const TextStyle(fontSize: 11)),
                                      ))
                                  .toList(),
                            ),
                          ],
                        ],
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 12),
                Expanded(
                  flex: 5,
                  child: Card(
                    child: Padding(
                      padding: const EdgeInsets.all(12),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Row(
                            children: [
                              const Icon(Icons.checklist_rtl, size: 18),
                              const SizedBox(width: 6),
                              const Text(
                                '收菜階段試運行 / 執行報告',
                                style: TextStyle(fontWeight: FontWeight.w600),
                              ),
                              const Spacer(),
                              if (harvest != null)
                                Text(
                                  '${harvest.dryRun ? "Dry-Run" : "實機"} · ${harvest.totalExecutedTaps}/${harvest.totalPlannedTaps} 次點擊',
                                  style: const TextStyle(
                                      fontSize: 12, color: Colors.black54),
                                ),
                            ],
                          ),
                          const Divider(),
                          if (harvest != null)
                            _buildNotices(context, harvest),
                          Expanded(
                            child: harvest == null
                                ? const Center(
                                    child: Text(
                                      '尚未執行試運行。\n\n建議首次聯調順序：\n1. 在 MuMu 12 打開 MementoMori（橫屏 1920x1080）停在主頁\n2. 點「實機截屏診斷」確認框線與紅點位置\n3. 執行 Dry-Run 核對點擊軌跡，標定完成後再實機試跑',
                                      style: TextStyle(
                                          fontSize: 13, color: Colors.black54),
                                    ),
                                  )
                                : ListView.separated(
                                    itemCount: harvest.stages.length,
                                    separatorBuilder: (_, __) =>
                                        const Divider(height: 1),
                                    itemBuilder: (ctx, idx) {
                                      final st = harvest.stages[idx];
                                      final color = st.blockedDiamondGuardTaps >
                                              0
                                          ? Colors.orange.shade800
                                          : (st.status.startsWith('COMPLETED')
                                              ? Colors.green.shade700
                                              : (st.status == 'DRY_RUN_PLANNED'
                                                  ? Colors.blue.shade700
                                                  : (st.status == 'RECONNECTED'
                                                      ? Colors.amber.shade800
                                                      : Colors.grey.shade600)));
                                      return ListTile(
                                        dense: true,
                                        leading: Icon(
                                          st.blockedDiamondGuardTaps > 0
                                              ? Icons.gpp_good
                                              : Icons.check_circle_outline,
                                          color: color,
                                          size: 20,
                                        ),
                                        title: Text(
                                          '${st.titleZhTw}  [${st.status}]',
                                          style: TextStyle(
                                            fontSize: 13,
                                            fontWeight: FontWeight.w600,
                                            color: color,
                                          ),
                                        ),
                                        subtitle: Text(
                                          st.detail,
                                          style: const TextStyle(fontSize: 12),
                                        ),
                                      );
                                    },
                                  ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}
