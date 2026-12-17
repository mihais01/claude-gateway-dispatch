import 'dart:async';

import 'package:flutter/material.dart';

import '../app_scope.dart';
import '../controllers/app_controller.dart';
import '../models/models.dart';
import '../services/api_client.dart';
import '../theme.dart';
import '../utils/format.dart';
import '../widgets/common.dart';
import 'pairing_screen.dart';

class SettingsTab extends StatefulWidget {
  const SettingsTab({super.key});

  @override
  State<SettingsTab> createState() => _SettingsTabState();
}

class _SettingsTabState extends State<SettingsTab> {
  AppController? _controller;
  String? _loadedForWorkstation;
  List<PublicDevice>? _devices;
  String? _devicesError;
  bool _loadingDevices = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _controller = AppScope.of(context);
    final workstationId = _controller!.activeWorkstation?.id;
    if (workstationId != null && workstationId != _loadedForWorkstation) {
      _loadedForWorkstation = workstationId;
      _devices = null;
      _devicesError = null;
      unawaited(_loadDevices());
    }
  }

  Future<void> _loadDevices() async {
    final controller = _controller;
    if (controller == null || _loadingDevices) return;
    setState(() {
      _loadingDevices = true;
      _devicesError = null;
    });
    try {
      final devices = await controller.fetchDevices();
      if (!mounted) return;
      setState(() => _devices = devices);
    } on ApiException catch (error) {
      if (!mounted || error.isUnauthorized) return;
      setState(() => _devicesError = error.message);
    } catch (_) {
      if (!mounted) return;
      setState(() => _devicesError = 'Could not load paired devices.');
    } finally {
      if (mounted) setState(() => _loadingDevices = false);
    }
  }

  void _showMessage(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(message)));
  }

  Future<bool> _confirm(String title, String message, {String confirmLabel = 'Confirm'}) async {
    final result = await showDialog<bool>(
      context: context,
      builder: (dialogContext) => AlertDialog(
        title: Text(title),
        content: Text(message),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(dialogContext).pop(false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(dialogContext).pop(true),
            child: Text(confirmLabel),
          ),
        ],
      ),
    );
    return result == true;
  }

  Future<void> _revokeDevice(PublicDevice device) async {
    final controller = _controller;
    if (controller == null) return;
    final confirmed = await _confirm(
      'Revoke device?',
      'Revoke "${device.name}"? It will need to pair again to reconnect.',
      confirmLabel: 'Revoke',
    );
    if (!confirmed || !mounted) return;
    try {
      await controller.revokeDevice(device.id);
      _showMessage('Device revoked');
      if (mounted && controller.isReady) await _loadDevices();
    } on ApiException catch (error) {
      if (mounted && !error.isUnauthorized) _showMessage(error.message);
    }
  }

  Future<void> _unpairActive() async {
    final controller = _controller;
    if (controller == null) return;
    final active = controller.activeWorkstation;
    if (active == null) return;
    final confirmed = await _confirm(
      'Unpair this phone?',
      'This revokes the device token on ${active.displayName} and removes the saved workstation from this phone.',
      confirmLabel: 'Unpair',
    );
    if (!confirmed || !mounted) return;
    try {
      await controller.unpairActiveDevice();
      _showMessage('Device revoked and workstation removed');
    } on ApiException catch (error) {
      if (mounted && !error.isUnauthorized) _showMessage(error.message);
    }
  }

  Future<void> _switchWorkstation(Workstation workstation) async {
    final controller = _controller;
    if (controller == null) return;
    try {
      await controller.switchWorkstation(workstation.id);
    } on ApiException catch (error) {
      _showMessage(error.message);
    }
  }

  Future<void> _removeWorkstation(Workstation workstation) async {
    final controller = _controller;
    if (controller == null) return;
    final confirmed = await _confirm(
      'Remove workstation?',
      'Revoke this phone on ${workstation.displayName} and remove it from the list?',
      confirmLabel: 'Remove',
    );
    if (!confirmed || !mounted) return;
    try {
      await controller.removeWorkstation(workstation.id);
      _showMessage('Workstation removed');
    } on ApiException catch (error) {
      if (mounted && !error.isUnauthorized) _showMessage(error.message);
    }
  }

  Future<void> _addWorkstation() async {
    final controller = _controller;
    if (controller == null) return;
    await Navigator.of(context).push(
      MaterialPageRoute<bool>(
        builder: (_) => PairingScreen(controller: controller),
      ),
    );
    if (mounted) await _loadDevices();
  }

  Future<void> _refreshDiagnostics() async {
    final controller = _controller;
    if (controller == null) return;
    await controller.refreshAll();
    _loadedForWorkstation = controller.activeWorkstation?.id;
    await _loadDevices();
  }

  Future<void> _pickQuietTime({required bool start}) async {
    final controller = _controller;
    if (controller == null) return;
    final prefs = controller.notificationPreferences;
    final initialMinutes =
        start ? prefs.quietHoursStartMinutes : prefs.quietHoursEndMinutes;
    final picked = await showTimePicker(
      context: context,
      initialTime: TimeOfDay(hour: initialMinutes ~/ 60, minute: initialMinutes % 60),
    );
    if (picked == null) return;
    final minutes = picked.hour * 60 + picked.minute;
    await controller.setNotificationPreferences(
      start
          ? prefs.copyWith(quietHoursStartMinutes: minutes)
          : prefs.copyWith(quietHoursEndMinutes: minutes),
    );
  }

  Future<void> _sendTestNotification() async {
    final controller = _controller;
    if (controller == null) return;
    try {
      await controller.sendTestNotification();
      _showMessage('Test notification sent');
    } on ApiException catch (error) {
      if (mounted && !error.isUnauthorized) _showMessage(error.message);
    } catch (_) {
      if (mounted) _showMessage('Could not send test notification.');
    }
  }

  @override
  Widget build(BuildContext context) {
    final controller = AppScope.of(context);
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final active = controller.activeWorkstation;
    final health = controller.health;
    final auth = controller.auth;
    final prefs = controller.notificationPreferences;
    final connectionLabel = switch (controller.connectionPhase) {
      ConnectionPhase.connected => 'Live',
      ConnectionPhase.connecting => 'Connecting',
      ConnectionPhase.reconnecting => 'Reconnecting',
      ConnectionPhase.disconnected => 'Offline',
    };

    return RefreshIndicator(
      onRefresh: _refreshDiagnostics,
      child: ListView(
        key: const Key('settings-list'),
        physics: const AlwaysScrollableScrollPhysics(),
        padding: const EdgeInsets.fromLTRB(16, 12, 16, 28),
        children: [
          const SectionHeader('Workstation'),
          if (active != null)
            Card(
              child: Padding(
                padding: const EdgeInsets.all(14),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Expanded(
                          child: Text(
                            active.displayName,
                            style: theme.textTheme.titleMedium
                                ?.copyWith(fontWeight: FontWeight.w700),
                          ),
                        ),
                        StatusBadge(
                          label: connectionLabel,
                          color: controller.connectionPhase == ConnectionPhase.connected
                              ? CrcPalette.of(context).textSuccess
                              : controller.connectionPhase == ConnectionPhase.disconnected
                                  ? scheme.error
                                  : scheme.tertiary,
                        ),
                      ],
                    ),
                    const SizedBox(height: 8),
                    InfoRow('URL', active.baseUrl, monospace: true),
                    InfoRow('Device', auth?.deviceName ?? active.deviceName),
                    InfoRow('Device ID', auth?.deviceId ?? active.deviceId, monospace: true),
                  ],
                ),
              ),
            ),
          const SizedBox(height: 10),
          Card(
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Expanded(
                        child: Text(
                          'Connection diagnostics',
                          style: theme.textTheme.titleSmall
                              ?.copyWith(fontWeight: FontWeight.w700),
                        ),
                      ),
                      TextButton.icon(
                        key: const Key('settings-refresh'),
                        onPressed: _refreshDiagnostics,
                        icon: const Icon(Icons.refresh, size: 16),
                        label: const Text('Refresh'),
                      ),
                    ],
                  ),
                  InfoRow('WebSocket', connectionLabel),
                  InfoRow('Resume cursor', '${controller.cursor}'),
                  InfoRow(
                    'Server',
                    health == null
                        ? 'unavailable'
                        : '${health.status} · v${health.version} · api ${health.api}',
                  ),
                  InfoRow('Database', health?.database ?? 'unknown'),
                  if (health != null)
                    InfoRow('Uptime', formatUptime(health.uptimeMs)),
                  if (controller.backgroundError != null) ...[
                    const SizedBox(height: 8),
                    ErrorBanner(controller.backgroundError!),
                  ],
                ],
              ),
            ),
          ),
          const SectionHeader('Paired devices'),
          if (_devicesError != null) ...[
            ErrorBanner(_devicesError!),
            const SizedBox(height: 8),
          ],
          Card(
            child: Padding(
              padding: const EdgeInsets.symmetric(vertical: 4),
              child: Column(
                children: [
                  if (_loadingDevices && _devices == null)
                    const Padding(
                      padding: EdgeInsets.all(16),
                      child: Center(child: CircularProgressIndicator()),
                    )
                  else if (_devices == null || _devices!.isEmpty)
                    const Padding(
                      padding: EdgeInsets.all(14),
                      child: Text('No paired devices reported by the workstation.'),
                    )
                  else
                    for (final device in _devices!)
                      ListTile(
                        leading: Icon(
                          device.id == active?.deviceId
                              ? Icons.smartphone
                              : Icons.devices_other_outlined,
                        ),
                        title: Text(device.name),
                        subtitle: Text(
                          '${device.id == active?.deviceId ? 'This phone' : 'Paired'} · last seen ${formatRelative(device.lastSeenAt)}',
                        ),
                        trailing: TextButton(
                          key: Key('device-revoke-${device.id}'),
                          onPressed: () => _revokeDevice(device),
                          style: TextButton.styleFrom(foregroundColor: scheme.error),
                          child: const Text('Revoke'),
                        ),
                      ),
                ],
              ),
            ),
          ),
          const SectionHeader('Workstations'),
          Card(
            child: Column(
              children: [
                for (final workstation in controller.workstations)
                  ListTile(
                    key: Key('workstation-row-${workstation.id}'),
                    leading: Icon(
                      workstation.id == active?.id
                          ? Icons.radio_button_checked
                          : Icons.radio_button_unchecked,
                      color: workstation.id == active?.id ? scheme.primary : null,
                    ),
                    title: Text(workstation.displayName),
                    subtitle: Text(
                      workstation.id == active?.id
                          ? '${workstation.baseUrl} · active'
                          : workstation.baseUrl,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                    trailing: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        if (workstation.id != active?.id)
                          TextButton(
                            key: Key('workstation-switch-${workstation.id}'),
                            onPressed: () => _switchWorkstation(workstation),
                            child: const Text('Use'),
                          ),
                        IconButton(
                          key: Key('workstation-remove-${workstation.id}'),
                          tooltip: 'Remove workstation',
                          onPressed: () => _removeWorkstation(workstation),
                          icon: const Icon(Icons.delete_outline),
                        ),
                      ],
                    ),
                  ),
                const Divider(),
                ListTile(
                  key: const Key('settings-add-workstation'),
                  leading: const Icon(Icons.add_link),
                  title: const Text('Pair another workstation'),
                  trailing: const Icon(Icons.chevron_right),
                  onTap: _addWorkstation,
                ),
                ListTile(
                  key: const Key('settings-unpair-active'),
                  leading: Icon(Icons.link_off, color: scheme.error),
                  title: Text(
                    'Unpair this phone',
                    style: TextStyle(color: scheme.error),
                  ),
                  subtitle: const Text('Revokes this device token on the workstation'),
                  onTap: active == null ? null : _unpairActive,
                ),
              ],
            ),
          ),
          const SectionHeader('Appearance'),
          Card(
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: SizedBox(
                width: double.infinity,
                child: SegmentedButton<ThemeMode>(
                  key: const Key('theme-selector'),
                  segments: const [
                    ButtonSegment(
                      value: ThemeMode.system,
                      icon: Icon(Icons.brightness_auto_outlined),
                      label: Text('System'),
                    ),
                    ButtonSegment(
                      value: ThemeMode.light,
                      icon: Icon(Icons.light_mode_outlined),
                      label: Text('Light'),
                    ),
                    ButtonSegment(
                      value: ThemeMode.dark,
                      icon: Icon(Icons.dark_mode_outlined),
                      label: Text('Dark'),
                    ),
                  ],
                  selected: {controller.themeMode},
                  onSelectionChanged: (selection) {
                    if (selection.isNotEmpty) {
                      controller.setThemeMode(selection.first);
                    }
                  },
                ),
              ),
            ),
          ),
          const SectionHeader('Conversation'),
          Card(
            child: SwitchListTile(
              key: const Key('settings-group-activity'),
              title: const Text('Bundle thinking & tool steps'),
              subtitle: const Text(
                'Group thinking, tool calls, shell scripts and outputs into one expandable card per turn',
              ),
              value: controller.groupConversationActivity,
              onChanged: (value) => controller.setGroupConversationActivity(value),
            ),
          ),
          const SectionHeader('Notifications'),
          Card(
            child: Column(
              children: [
                Padding(
                  padding: const EdgeInsets.fromLTRB(16, 12, 8, 4),
                  child: Row(
                    children: [
                      Icon(
                        controller.notificationServerState?.providerConfigured == true
                            ? Icons.notifications_active_outlined
                            : Icons.notifications_off_outlined,
                        size: 20,
                      ),
                      const SizedBox(width: 10),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              controller.notificationServerState?.providerConfigured == true
                                  ? 'Delivery provider: ${controller.notificationServerState!.provider}'
                                  : 'Delivery provider not configured on workstation',
                              key: const Key('notify-provider-status'),
                              style: theme.textTheme.bodyMedium
                                  ?.copyWith(fontWeight: FontWeight.w600),
                            ),
                            Text(
                              controller.notificationServerState?.providerConfigured == true
                                  ? (controller.notificationServerState!.enabled
                                      ? 'Notifications enabled'
                                      : 'Notifications disabled on workstation')
                                  : 'Set ntfy_url and ntfy_topic on the workstation to enable push delivery.',
                              style: theme.textTheme.bodySmall
                                  ?.copyWith(color: scheme.onSurfaceVariant),
                            ),
                          ],
                        ),
                      ),
                      TextButton(
                        key: const Key('notify-send-test'),
                        onPressed: controller.sendingTestNotification ||
                                controller.notificationServerState?.providerConfigured != true
                            ? null
                            : _sendTestNotification,
                        child: controller.sendingTestNotification
                            ? const SizedBox(
                                width: 16,
                                height: 16,
                                child: CircularProgressIndicator(strokeWidth: 2),
                              )
                            : const Text('Send test'),
                      ),
                    ],
                  ),
                ),
                if (controller.notificationSyncError != null)
                  Padding(
                    padding: const EdgeInsets.fromLTRB(16, 4, 16, 8),
                    child: ErrorBanner(controller.notificationSyncError!),
                  ),
                const Divider(),
                SwitchListTile(
                  key: const Key('notify-privacy-safe'),
                  title: const Text('Privacy-safe summaries'),
                  subtitle: const Text(
                    'Hide prompt and response content from notification text (recommended)',
                  ),
                  value: prefs.privacySafeContent,
                  onChanged: (value) => controller.setNotificationPreferences(
                    prefs.copyWith(privacySafeContent: value),
                  ),
                ),
                SwitchListTile(
                  key: const Key('notify-project-name'),
                  title: const Text('Include project name'),
                  subtitle: const Text('Off by default; may reveal private project names'),
                  value: prefs.includeProjectName,
                  onChanged: (value) => controller.setNotificationPreferences(
                    prefs.copyWith(includeProjectName: value),
                  ),
                ),
                SwitchListTile(
                  key: const Key('notify-quiet-hours'),
                  title: const Text('Quiet hours'),
                  subtitle: const Text('Suppress non-urgent notifications during this window'),
                  value: prefs.quietHoursEnabled,
                  onChanged: (value) => controller.setNotificationPreferences(
                    prefs.copyWith(quietHoursEnabled: value),
                  ),
                ),
                if (prefs.quietHoursEnabled) ...[
                  ListTile(
                    title: const Text('Quiet hours start'),
                    trailing: Text(formatTimeOfDay(prefs.quietHoursStartMinutes)),
                    onTap: () => _pickQuietTime(start: true),
                  ),
                  ListTile(
                    title: const Text('Quiet hours end'),
                    trailing: Text(formatTimeOfDay(prefs.quietHoursEndMinutes)),
                    onTap: () => _pickQuietTime(start: false),
                  ),
                ],
                Padding(
                  padding: const EdgeInsets.fromLTRB(16, 4, 16, 12),
                  child: Text(
                    'Preferences sync to the workstation. Push delivery requires a configured ntfy provider and a receiving ntfy-compatible client on the phone; background delivery is not yet validated on a device.',
                    style: theme.textTheme.bodySmall
                        ?.copyWith(color: scheme.onSurfaceVariant),
                  ),
                ),
              ],
            ),
          ),
          const SectionHeader('About'),
          Card(
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    'Claude Remote Control',
                    style: theme.textTheme.titleSmall
                        ?.copyWith(fontWeight: FontWeight.w700),
                  ),
                  const SizedBox(height: 4),
                  Text(
                    'Version 0.1.0 · MIT License\nIndependent open-source project, not affiliated with or endorsed by Anthropic.\n'
                    'Pair only over a private network such as Tailscale. Approvals apply once and never persist permissions.',
                    style: theme.textTheme.bodySmall
                        ?.copyWith(color: scheme.onSurfaceVariant),
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}
