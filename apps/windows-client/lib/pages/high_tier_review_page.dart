import 'package:flutter/material.dart';
import '../services/daemon_service.dart';

/// Tier-1 Automatic Maintenance Preview + Tier-2 High-Star Pending Actions Review Desk
/// (`FEAT-FGO-04..14`, `FEAT-SAFE-03`, `FEAT-UI-03`).
class HighTierReviewPage extends StatelessWidget {
  final DaemonService daemon;
  const HighTierReviewPage({super.key, required this.daemon});

  @override
  Widget build(BuildContext context) {
    final pending = daemon.pendingActions;
    final plan = daemon.lastMaintenancePlan;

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
                '高阶待办集中审阅台（二级显式二次确认 · ${daemon.activeAccountId}）',
                style: Theme.of(context).textTheme.headlineSmall,
              ),
              FilledButton.icon(
                onPressed: (daemon.connected && !daemon.plannerBusy)
                    ? () => daemon.runMaintenancePlanner()
                    : null,
                icon: const Icon(Icons.auto_fix_high, size: 18),
                label: Text(
                  daemon.plannerBusy ? '核算中...' : '生成低/高阶维护计划',
                ),
              ),
              OutlinedButton.icon(
                onPressed:
                    daemon.connected ? daemon.refreshPendingActions : null,
                icon: const Icon(Icons.refresh, size: 18),
                label: const Text('刷新队列'),
              ),
            ],
          ),
          const SizedBox(height: 6),
          const Text(
            '所有 4★/5★ 从者升宝、礼装满破、满宝溢出变还与圣杯/结晶操作均在此停驻，必须由您审阅双仓依据并主动点击二次确认签发一次性 15 分钟 Quota Token 后方可执行。',
          ),
          if (plan != null) ...[
            const SizedBox(height: 10),
            Container(
              width: double.infinity,
              padding: const EdgeInsets.all(10),
              decoration: BoxDecoration(
                color: plan.dualContainerFresh
                    ? Colors.green.shade50
                    : Colors.orange.shade50,
                borderRadius: BorderRadius.circular(8),
                border: Border.all(
                  color: plan.dualContainerFresh
                      ? Colors.green.shade300
                      : Colors.orange.shade300,
                ),
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Icon(
                        plan.dualContainerFresh
                            ? Icons.verified_outlined
                            : Icons.shield_outlined,
                        size: 18,
                        color: plan.dualContainerFresh
                            ? Colors.green.shade800
                            : Colors.orange.shade900,
                      ),
                      const SizedBox(width: 6),
                      Expanded(
                        child: Text(
                          plan.dualContainerFresh
                              ? '双仓新鲜度门禁 (FEAT-SAFE-03) 通过 ✓ · 一级自动建议 ${plan.lowTierSteps.length} 项 · 高阶待办 ${plan.proposedHighTierCount} 项（新增入队 ${plan.newlyEnqueuedHighTierCount}）'
                              : '双仓新鲜度门禁未通过（缺失/超期：${plan.missingOrStaleContainers.join(", ")}）— 已物理清零灵基变还配额，请先完成现行所持 + 灵基保管室盘点',
                          style: const TextStyle(
                            fontWeight: FontWeight.w600,
                            fontSize: 12.5,
                          ),
                        ),
                      ),
                    ],
                  ),
                  if (plan.lowTierSteps.isNotEmpty) ...[
                    const SizedBox(height: 6),
                    Wrap(
                      spacing: 6,
                      runSpacing: 4,
                      children: plan.lowTierSteps
                          .take(8)
                          .map((s) => Chip(
                                visualDensity: VisualDensity.compact,
                                label: Text(
                                  '[一级] ${s.description}',
                                  style: const TextStyle(fontSize: 11),
                                ),
                              ))
                          .toList(),
                    ),
                  ],
                ],
              ),
            ),
          ],
          const SizedBox(height: 14),
          Expanded(
            child: pending.isEmpty
                ? const Center(
                    child: Text(
                      '当前无待审阅的高阶危险操作。\n可点击上方「生成低/高阶维护计划」基于最新双仓账本核算 4★/5★ 升宝、满破与溢出建议。',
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
                              Text('来源插件：${act.pluginId} · 双仓依据快照：${act.evidence}'),
                              const SizedBox(height: 12),
                              if (isPending)
                                Row(
                                  mainAxisAlignment: MainAxisAlignment.end,
                                  children: [
                                    OutlinedButton.icon(
                                      onPressed: () =>
                                          daemon.rejectPendingAction(act.actionId),
                                      icon: const Icon(Icons.close),
                                      label: const Text('拒绝 / 忽略'),
                                    ),
                                    const SizedBox(width: 10),
                                    FilledButton.icon(
                                      onPressed: () =>
                                          daemon.approvePendingAction(act.actionId),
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
