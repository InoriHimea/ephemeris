import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import '../models/ephemeris_models.dart';
import '../services/daemon_service.dart';

/// Live streaming runtime log viewer with level/category/keyword filtering,
/// auto-scroll tailing, one-click copy/export, and disk log directory access.
class RuntimeLogsPage extends StatefulWidget {
  final DaemonService daemon;
  const RuntimeLogsPage({super.key, required this.daemon});

  @override
  State<RuntimeLogsPage> createState() => _RuntimeLogsPageState();
}

class _RuntimeLogsPageState extends State<RuntimeLogsPage> {
  final _searchCtrl = TextEditingController();
  final _scrollCtrl = ScrollController();

  String _minLevel = 'ALL'; // ALL | DEBUG | INFO | WARN | ERROR
  String _category = 'all';
  bool _autoScroll = true;
  int _lastSeenCount = 0;

  static const _categories = <Map<String, String>>[
    {'value': 'all', 'label': '全部模块'},
    {'value': 'nav', 'label': '自动导航 (nav)'},
    {'value': 'filter', 'label': '游戏内筛选 (filter)'},
    {'value': 'scan', 'label': '仓库盘点 (scan)'},
    {'value': 'vision', 'label': '视觉识别 (vision)'},
    {'value': 'device', 'label': '设备驱动 (device)'},
    {'value': 'ai', 'label': 'AI 辅助 (ai)'},
    {'value': 'daemon', 'label': '守护进程 (daemon)'},
  ];

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      widget.daemon.clearUnreadErrorLogs();
      if (widget.daemon.connected) {
        widget.daemon.refreshRuntimeLogs();
      }
    });
  }

  @override
  void dispose() {
    _searchCtrl.dispose();
    _scrollCtrl.dispose();
    super.dispose();
  }

  static int _levelRank(String level) {
    switch (level.toUpperCase()) {
      case 'DEBUG':
        return 1;
      case 'INFO':
        return 2;
      case 'WARN':
        return 3;
      case 'ERROR':
        return 4;
      default:
        return 0;
    }
  }

  List<RuntimeLogEntryModel> _filteredLogs(List<RuntimeLogEntryModel> all) {
    final minRank = _minLevel == 'ALL' ? 0 : _levelRank(_minLevel);
    final kw = _searchCtrl.text.trim().toLowerCase();
    return all.where((e) {
      if (_levelRank(e.level) < minRank) return false;
      if (_category != 'all' && e.category.toLowerCase() != _category) return false;
      if (kw.isNotEmpty) {
        final hit = e.message.toLowerCase().contains(kw) ||
            e.category.toLowerCase().contains(kw) ||
            e.level.toLowerCase().contains(kw);
        if (!hit) return false;
      }
      return true;
    }).toList();
  }

  Color _levelColor(String level) {
    switch (level) {
      case 'ERROR':
        return Colors.red.shade400;
      case 'WARN':
        return Colors.amber.shade400;
      case 'DEBUG':
        return Colors.grey.shade400;
      default:
        return Colors.lightBlue.shade300;
    }
  }

  void _maybeAutoScroll(int count) {
    if (!_autoScroll || count == _lastSeenCount) return;
    _lastSeenCount = count;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (_scrollCtrl.hasClients) {
        _scrollCtrl.jumpTo(_scrollCtrl.position.maxScrollExtent);
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final daemon = widget.daemon;
    if (daemon.unreadErrorLogCount > 0) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        daemon.clearUnreadErrorLogs();
      });
    }

    final filtered = _filteredLogs(daemon.runtimeLogs);
    _maybeAutoScroll(filtered.length);

    return Padding(
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          // Header
          Wrap(
            crossAxisAlignment: WrapCrossAlignment.center,
            spacing: 8,
            runSpacing: 6,
            children: [
              Text('实时运行日志', style: Theme.of(context).textTheme.headlineSmall),
              Chip(
                label: Text(
                  '显示 ${filtered.length} / 缓冲 ${daemon.runtimeLogs.length} 条',
                  style: const TextStyle(fontSize: 12),
                ),
                visualDensity: VisualDensity.compact,
              ),
              OutlinedButton.icon(
                onPressed: daemon.connected ? daemon.refreshRuntimeLogs : null,
                icon: const Icon(Icons.refresh, size: 16),
                label: const Text('刷新'),
              ),
              OutlinedButton.icon(
                onPressed: filtered.isNotEmpty
                    ? () {
                        final text = filtered.map((e) => e.formattedLine()).join('\n');
                        Clipboard.setData(ClipboardData(text: text));
                        ScaffoldMessenger.of(context).showSnackBar(
                          SnackBar(content: Text('已复制 ${filtered.length} 条日志到剪贴板')),
                        );
                      }
                    : null,
                icon: const Icon(Icons.copy_all_outlined, size: 16),
                label: const Text('复制当前日志'),
              ),
              OutlinedButton.icon(
                onPressed: daemon.connected
                    ? () async {
                        final path = await daemon.exportRuntimeLogs(
                          level: _minLevel,
                          category: _category,
                        );
                        if (path != null && context.mounted) {
                          ScaffoldMessenger.of(context).showSnackBar(
                            SnackBar(content: Text('已导出日志：$path')),
                          );
                        }
                      }
                    : null,
                icon: const Icon(Icons.download_outlined, size: 16),
                label: const Text('导出 .log'),
              ),
              OutlinedButton.icon(
                onPressed: daemon.logDir != null ? daemon.openLogDirectory : null,
                icon: const Icon(Icons.folder_open_outlined, size: 16),
                label: const Text('打开日志目录'),
              ),
              TextButton.icon(
                onPressed: daemon.connected ? daemon.clearRuntimeLogs : null,
                icon: const Icon(Icons.delete_sweep_outlined, size: 16),
                label: const Text('清空视图'),
              ),
            ],
          ),
          const SizedBox(height: 8),

          // Filter toolbar
          Card(
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
              child: Wrap(
                crossAxisAlignment: WrapCrossAlignment.center,
                spacing: 10,
                runSpacing: 6,
                children: [
                  for (final lvl in const ['ALL', 'DEBUG', 'INFO', 'WARN', 'ERROR'])
                    ChoiceChip(
                      label: Text(
                        lvl == 'ALL' ? '全部' : lvl,
                        style: const TextStyle(fontSize: 12),
                      ),
                      selected: _minLevel == lvl,
                      visualDensity: VisualDensity.compact,
                      onSelected: (_) => setState(() => _minLevel = lvl),
                    ),
                  DropdownButton<String>(
                    value: _category,
                    isDense: true,
                    items: [
                      for (final c in _categories)
                        DropdownMenuItem(
                          value: c['value']!,
                          child: Text(c['label']!, style: const TextStyle(fontSize: 12)),
                        ),
                    ],
                    onChanged: (v) {
                      if (v != null) setState(() => _category = v);
                    },
                  ),
                  SizedBox(
                    width: 240,
                    child: TextField(
                      controller: _searchCtrl,
                      onChanged: (_) => setState(() {}),
                      decoration: InputDecoration(
                        hintText: '搜索关键词（如 坐标 / 筛选 / 容量）',
                        prefixIcon: const Icon(Icons.search, size: 16),
                        isDense: true,
                        border: const OutlineInputBorder(),
                        contentPadding: const EdgeInsets.symmetric(horizontal: 8, vertical: 8),
                        suffixIcon: _searchCtrl.text.isNotEmpty
                            ? IconButton(
                                icon: const Icon(Icons.clear, size: 16),
                                onPressed: () {
                                  _searchCtrl.clear();
                                  setState(() {});
                                },
                              )
                            : null,
                      ),
                    ),
                  ),
                  FilterChip(
                    label: const Text('自动滚到底部', style: TextStyle(fontSize: 12)),
                    selected: _autoScroll,
                    visualDensity: VisualDensity.compact,
                    onSelected: (v) => setState(() => _autoScroll = v),
                  ),
                ],
              ),
            ),
          ),

          if (daemon.currentLogFile != null)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 4, horizontal: 4),
              child: SelectableText(
                '持久化日志文件：${daemon.currentLogFile}（每日自动滚动归档，保留 14 天）',
                style: const TextStyle(fontSize: 11, color: Colors.blueGrey),
              ),
            ),

          // Terminal-style log viewport
          Expanded(
            child: Card(
              color: const Color(0xFF0F172A),
              clipBehavior: Clip.antiAlias,
              child: filtered.isEmpty
                  ? const Center(
                      child: Text(
                        '暂无符合条件的运行日志。执行盘点、自动切仓、游戏内筛选或 AI 识屏后，每一步详细操作将实时显示在此处。',
                        style: TextStyle(color: Colors.white60, fontSize: 13),
                      ),
                    )
                  : SelectionArea(
                      child: ListView.builder(
                        controller: _scrollCtrl,
                        padding: const EdgeInsets.all(10),
                        itemCount: filtered.length,
                        itemBuilder: (context, index) {
                          final e = filtered[index];
                          final lvlColor = _levelColor(e.level);
                          return Padding(
                            padding: const EdgeInsets.symmetric(vertical: 2),
                            child: Row(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                SizedBox(
                                  width: 92,
                                  child: Text(
                                    e.formattedTime(),
                                    style: const TextStyle(
                                      fontFamily: 'Consolas',
                                      fontSize: 12,
                                      color: Color(0xFF94A3B8),
                                    ),
                                  ),
                                ),
                                Container(
                                  width: 54,
                                  margin: const EdgeInsets.only(right: 6),
                                  padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 1),
                                  decoration: BoxDecoration(
                                    color: lvlColor.withValues(alpha: 0.16),
                                    borderRadius: BorderRadius.circular(4),
                                    border: Border.all(color: lvlColor.withValues(alpha: 0.5)),
                                  ),
                                  child: Text(
                                    e.level,
                                    textAlign: TextAlign.center,
                                    style: TextStyle(
                                      fontFamily: 'Consolas',
                                      fontSize: 11,
                                      fontWeight: FontWeight.w600,
                                      color: lvlColor,
                                    ),
                                  ),
                                ),
                                Container(
                                  width: 62,
                                  margin: const EdgeInsets.only(right: 8),
                                  padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 1),
                                  decoration: BoxDecoration(
                                    color: Colors.white10,
                                    borderRadius: BorderRadius.circular(4),
                                  ),
                                  child: Text(
                                    e.category,
                                    textAlign: TextAlign.center,
                                    overflow: TextOverflow.ellipsis,
                                    style: const TextStyle(
                                      fontFamily: 'Consolas',
                                      fontSize: 11,
                                      color: Color(0xFFCBD5E1),
                                    ),
                                  ),
                                ),
                                Expanded(
                                  child: Text(
                                    e.message,
                                    style: TextStyle(
                                      fontFamily: 'Consolas',
                                      fontSize: 12.5,
                                      height: 1.35,
                                      color: e.level == 'ERROR'
                                          ? Colors.red.shade200
                                          : (e.level == 'WARN'
                                              ? Colors.amber.shade200
                                              : const Color(0xFFE2E8F0)),
                                    ),
                                  ),
                                ),
                              ],
                            ),
                          );
                        },
                      ),
                    ),
            ),
          ),
        ],
      ),
    );
  }
}
