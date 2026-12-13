import 'package:flutter/material.dart';
import '../services/daemon_service.dart';

/// Tier-2 High-Star Pending Actions Review Desk (`T3-11`, `FEAT-UI-03`).
class HighTierReviewPage extends StatelessWidget {
  final DaemonService daemon;
  const HighTierReviewPage({super.key, required this.daemon});

  @override
  Widget build(BuildContext context) {
    final pending = daemon.pendingActions;
    return Padding(
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Text('高阶待办集中审阅台（二级显式二次确认）',
                  style: Theme.of(context).textTheme.headlineSmall),
              const Spacer(),
              OutlinedButton.icon(
                onPressed: daemon.connected ? daemon.refreshPendingActions : null,
                icon: const Icon(Icons.refresh),
                label: const Text('刷新队列'),
              ),
            ],
          ),
          const SizedBox(height: 6),
          const Text(
            '所有 4★/5★ 从者升宝、礼装满破、满宝溢出变还与圣杯/结晶操作均在此停驻，必须由您审阅双仓依据并主动点击二次确认签发一次性 15 分钟 Quota Token 后方可执行。',
          ),
          const SizedBox(height: 16),
          Expanded(
            child: pending.isEmpty
                ? const Center(
                    child: Text(
                      '当前无待审阅的高阶危险操作。\n所有高星资产处于安全只读保护状态。',
                      textAlign: TextAlign.center,
                      style: TextStyle(color: Colors.blueGrey),
                    ),
                  )
                : ListView.builder(
                    itemCount: pending.length,
                    itemBuilder: (context, i) {
                      final act = pending[i];
                      final isPending = act.status == 'PENDING_USER_REVIEW';
                      return Card(
                        color: isPending ? Colors.amber.shade50 : null,
                        margin: const EdgeInsets.only(bottom: 12),
                        child: Padding(
                          padding: const EdgeInsets.all(14),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Row(
                                children: [
                                  Chip(label: Text(act.actionType)),
                                  const SizedBox(width: 8),
                                  Text(
                                    '${act.assetName} (${act.assetId}) × ${act.plannedQty}',
                                    style: const TextStyle(
                                      fontSize: 16,
                                      fontWeight: FontWeight.bold,
                                    ),
                                  ),
                                  const Spacer(),
                                  Chip(label: Text(act.status)),
                                ],
                              ),
                              const SizedBox(height: 8),
                              Text('双仓依据快照：${act.evidence}'),
                              const SizedBox(height: 12),
                              if (isPending)
                                Row(
                                  mainAxisAlignment: MainAxisAlignment.end,
                                  children: [
                                    OutlinedButton.icon(
                                      onPressed: () => daemon.rejectPendingAction(act.actionId),
                                      icon: const Icon(Icons.close),
                                      label: const Text('拒绝 / 忽略'),
                                    ),
                                    const SizedBox(width: 10),
                                    FilledButton.icon(
                                      onPressed: () => daemon.approvePendingAction(act.actionId),
                                      icon: const Icon(Icons.verified_user),
                                      label: const Text('二次确认并签发 Quota Token'),
                                    ),
                                  ],
                                ),
                            ],
                          ),
                        ),
                      );
                    },
                  ),
          ),
        ],
      ),
    );
  }
}
