import 'package:flutter/material.dart';

import '../app_scope.dart';
import '../controllers/app_controller.dart';
import '../theme.dart';
import '../widgets/common.dart';
import 'approvals_tab.dart';
import 'dashboard_tab.dart';
import 'settings_tab.dart';

class HomeShell extends StatefulWidget {
  const HomeShell({super.key});

  @override
  State<HomeShell> createState() => _HomeShellState();
}

class _HomeShellState extends State<HomeShell> {
  int _index = 0;

  @override
  Widget build(BuildContext context) {
    final controller = AppScope.of(context);
    final pending = controller.pendingInteractions.length;
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final connection = controller.connectionPhase;
    final (connectionLabel, connectionColor) = switch (connection) {
      ConnectionPhase.connected => ('Live', CrcPalette.of(context).textSuccess),
      ConnectionPhase.connecting => ('Connecting', scheme.tertiary),
      ConnectionPhase.reconnecting => ('Reconnecting', scheme.tertiary),
      ConnectionPhase.disconnected => ('Offline', scheme.error),
    };
    final showBanner = connection != ConnectionPhase.connected;
    return Scaffold(
      appBar: AppBar(
        titleSpacing: 16,
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              'Claude Remote Control',
              style: theme.textTheme.titleMedium
                  ?.copyWith(fontWeight: FontWeight.w700),
            ),
            Text(
              controller.activeWorkstation?.displayName ?? '',
              style: theme.textTheme.bodySmall
                  ?.copyWith(color: scheme.onSurfaceVariant),
            ),
          ],
        ),
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 12),
            child: StatusBadge(label: connectionLabel, color: connectionColor),
          ),
        ],
      ),
      body: Column(
        children: [
          if (showBanner)
            Container(
              width: double.infinity,
              color: scheme.tertiaryContainer,
              padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
              child: Row(
                children: [
                  Icon(Icons.wifi_tethering_off_outlined,
                      size: 16, color: scheme.onTertiaryContainer),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text(
                      connection == ConnectionPhase.reconnecting
                          ? 'Connection lost — reconnecting. Pending approvals stay visible; drafts are preserved.'
                          : 'Workstation unreachable. Nothing will be approved automatically.',
                      style: theme.textTheme.bodySmall
                          ?.copyWith(color: scheme.onTertiaryContainer),
                    ),
                  ),
                ],
              ),
            ),
          Expanded(
            child: IndexedStack(
              index: _index,
              children: [
                DashboardTab(onOpenApprovals: () => setState(() => _index = 1)),
                const ApprovalsTab(),
                const SettingsTab(),
              ],
            ),
          ),
        ],
      ),
      bottomNavigationBar: NavigationBar(
        selectedIndex: _index,
        onDestinationSelected: (value) => setState(() => _index = value),
        destinations: [
          const NavigationDestination(
            icon: Icon(Icons.dashboard_outlined),
            selectedIcon: Icon(Icons.dashboard),
            label: 'Dashboard',
          ),
          NavigationDestination(
            icon: Badge.count(
              count: pending,
              isLabelVisible: pending > 0,
              child: const Icon(Icons.verified_user_outlined),
            ),
            selectedIcon: Badge.count(
              count: pending,
              isLabelVisible: pending > 0,
              child: const Icon(Icons.verified_user),
            ),
            label: 'Approvals',
          ),
          const NavigationDestination(
            icon: Icon(Icons.settings_outlined),
            selectedIcon: Icon(Icons.settings),
            label: 'Settings',
          ),
        ],
      ),
    );
  }
}
