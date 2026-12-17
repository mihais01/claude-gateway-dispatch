import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';

import '../app_scope.dart';
import '../controllers/app_controller.dart';
import '../models/models.dart';
import '../services/api_client.dart';
import '../utils/format.dart';
import '../widgets/common.dart';
import 'permission_screen.dart';

class SessionScreen extends StatefulWidget {
  const SessionScreen({super.key, required this.sessionId});

  final String sessionId;

  @override
  State<SessionScreen> createState() => _SessionScreenState();
}

class _SessionScreenState extends State<SessionScreen> {
  final _draftController = TextEditingController();
  AppController? _controller;
  bool _initialized = false;
  bool _settingProgrammatic = false;
  String? _sendError;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _controller = AppScope.of(context);
    if (!_initialized) {
      _initialized = true;
      _draftController.addListener(_onDraftChanged);
      unawaited(_loadDraft(_controller!));
    }
  }

  Future<void> _loadDraft(AppController controller) async {
    await controller.loadDraft(widget.sessionId);
    if (!mounted) return;
    final text = controller.draftFor(widget.sessionId);
    if (_draftController.text.isEmpty && text.isNotEmpty) {
      _settingProgrammatic = true;
      _draftController.text = text;
      _settingProgrammatic = false;
      if (mounted) setState(() {});
    }
  }

  void _onDraftChanged() {
    if (_settingProgrammatic) return;
    _controller?.updateDraft(widget.sessionId, _draftController.text);
    if (mounted) setState(() {});
  }

  @override
  void dispose() {
    _draftController.removeListener(_onDraftChanged);
    _draftController.dispose();
    super.dispose();
  }

  Future<void> _send() async {
    final controller = _controller;
    if (controller == null) return;
    final text = _draftController.text;
    if (text.trim().isEmpty || controller.sendingSessions.contains(widget.sessionId)) {
      return;
    }
    setState(() => _sendError = null);
    try {
      await controller.submitPrompt(widget.sessionId, text);
      if (!mounted) return;
      _settingProgrammatic = true;
      _draftController.clear();
      _settingProgrammatic = false;
      setState(() {});
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Prompt queued for delivery')),
      );
    } on ApiException catch (error) {
      if (!mounted) return;
      if (error.isUnauthorized) return;
      setState(() => _sendError = error.message);
    } catch (_) {
      if (!mounted) return;
      setState(() => _sendError = 'Could not send the prompt. Your draft was kept.');
    }
  }

  Future<void> _retryPrompt(PromptRecord prompt) async {
    final controller = _controller;
    if (controller == null) return;
    final uncertain = prompt.status == PromptStatus.deliveryUncertain;
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (dialogContext) => AlertDialog(
        title: Text(uncertain ? 'Resend uncertain prompt?' : 'Retry failed prompt?'),
        content: Text(
          uncertain
              ? 'Delivery was not confirmed. Resending could duplicate the prompt in Claude Desktop. Only resend if you have checked the session.'
              : 'Send this prompt again as a new request?',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(dialogContext).pop(false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            key: const Key('retry-confirm'),
            onPressed: () => Navigator.of(dialogContext).pop(true),
            child: const Text('Send again'),
          ),
        ],
      ),
    );
    if (confirmed != true || !mounted) return;
    try {
      await controller.submitPrompt(widget.sessionId, prompt.prompt);
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Prompt queued again')),
      );
    } on ApiException catch (error) {
      if (!mounted || error.isUnauthorized) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text(error.message)),
      );
    }
  }

  Future<void> _showSessionNotificationSheet(Session session) async {
    final controller = _controller;
    if (controller == null) return;
    await showModalBottomSheet<void>(
      context: context,
      builder: (sheetContext) {
        return StatefulBuilder(
          builder: (context, setSheetState) {
            final prefs = controller.sessionNotificationPrefsFor(session.id);
            Future<void> update({bool? muted, bool? reminders}) async {
              try {
                await controller.updateSessionNotificationPrefs(
                  session.id,
                  muted: muted ?? prefs.muted,
                  remindersEnabled: reminders ?? prefs.remindersEnabled,
                );
                if (sheetContext.mounted) setSheetState(() {});
                if (mounted) setState(() {});
              } on ApiException catch (error) {
                if (sheetContext.mounted && !error.isUnauthorized) {
                  ScaffoldMessenger.of(sheetContext).showSnackBar(
                    SnackBar(content: Text(error.message)),
                  );
                }
              }
            }

            return SafeArea(
              child: Padding(
                padding: const EdgeInsets.fromLTRB(16, 16, 16, 12),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      'Notifications for this session',
                      style: Theme.of(context)
                          .textTheme
                          .titleMedium
                          ?.copyWith(fontWeight: FontWeight.w700),
                    ),
                    const SizedBox(height: 4),
                    Text(
                      session.title.isEmpty ? session.id : session.title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: Theme.of(context).textTheme.bodySmall?.copyWith(
                            color: Theme.of(context).colorScheme.onSurfaceVariant,
                          ),
                    ),
                    const SizedBox(height: 8),
                    SwitchListTile(
                      key: const Key('session-mute-switch'),
                      contentPadding: EdgeInsets.zero,
                      title: const Text('Mute notifications for this session'),
                      subtitle: const Text('Suppresses all notifications, including permissions'),
                      value: prefs.muted,
                      onChanged: (value) => update(muted: value),
                    ),
                    SwitchListTile(
                      key: const Key('session-reminders-switch'),
                      contentPadding: EdgeInsets.zero,
                      title: const Text('Permission reminders'),
                      subtitle: const Text('Remind me if a permission request stays unanswered'),
                      value: prefs.remindersEnabled,
                      onChanged: prefs.muted ? null : (value) => update(reminders: value),
                    ),
                  ],
                ),
              ),
            );
          },
        );
      },
    );
  }

  @override
  Widget build(BuildContext context) {
    final controller = AppScope.of(context);
    final session = controller.sessionById(widget.sessionId);
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    if (session == null) {
      return Scaffold(
        appBar: AppBar(title: const Text('Session')),
        body: const EmptyState(
          icon: Icons.terminal_outlined,
          title: 'Session not found',
          message: 'It may have been removed when the workstation state changed.',
        ),
      );
    }
    final pendingInteractions = controller.interactionsForSession(session.id);
    final prompts = controller.promptsFor(session.id);
    final events = controller.eventsForSession(session.id);
    final sending = controller.sendingSessions.contains(session.id);
    final canSend = _draftController.text.trim().isNotEmpty && !sending;

    return Scaffold(
      appBar: AppBar(
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              session.project.isEmpty ? 'Session' : session.project,
              style: theme.textTheme.titleMedium?.copyWith(fontWeight: FontWeight.w700),
            ),
            Text(
              session.title,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
            ),
          ],
        ),
        actions: [
          IconButton(
            key: const Key('session-notifications-btn'),
            tooltip: 'Session notifications',
            icon: Icon(
              controller.sessionNotificationPrefsFor(session.id).muted
                  ? Icons.notifications_off_outlined
                  : Icons.notifications_outlined,
            ),
            onPressed: () => _showSessionNotificationSheet(session),
          ),
        ],
      ),
      body: Column(
        children: [
          Expanded(
            child: RefreshIndicator(
              onRefresh: () async {
                await controller.refreshSessions();
                await controller.refreshInteractions();
                await controller.refreshPrompts(session.id);
              },
              child: ListView(
                key: const Key('session-list'),
                physics: const AlwaysScrollableScrollPhysics(),
                padding: const EdgeInsets.fromLTRB(16, 12, 16, 20),
                children: [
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
                                  session.title.isEmpty ? session.id : session.title,
                                  style: theme.textTheme.titleSmall
                                      ?.copyWith(fontWeight: FontWeight.w700),
                                ),
                              ),
                              const SizedBox(width: 8),
                              SessionStateBadge(session.state),
                            ],
                          ),
                          const SizedBox(height: 6),
                          InfoRow('Session', session.id, monospace: true),
                          InfoRow('Directory', session.cwd, monospace: true),
                          if (session.currentTool != null)
                            InfoRow('Current tool', session.currentTool!, monospace: true),
                          InfoRow('Last activity', formatRelative(session.lastActivity)),
                        ],
                      ),
                    ),
                  ),
                  if (pendingInteractions.isNotEmpty) ...[
                    const SizedBox(height: 10),
                    for (final interaction in pendingInteractions)
                      Padding(
                        padding: const EdgeInsets.only(bottom: 8),
                        child: Card(
                          color: scheme.tertiaryContainer,
                          child: Padding(
                            padding: const EdgeInsets.all(12),
                            child: Row(
                              children: [
                                Icon(Icons.gpp_maybe_outlined,
                                    color: scheme.onTertiaryContainer),
                                const SizedBox(width: 10),
                                Expanded(
                                  child: Column(
                                    crossAxisAlignment: CrossAxisAlignment.start,
                                    children: [
                                      Text(
                                        'Permission needed · ${interaction.toolName}',
                                        style: theme.textTheme.titleSmall?.copyWith(
                                          color: scheme.onTertiaryContainer,
                                          fontWeight: FontWeight.w700,
                                        ),
                                      ),
                                      Text(
                                        interaction.summary,
                                        maxLines: 2,
                                        overflow: TextOverflow.ellipsis,
                                        style: theme.textTheme.bodySmall?.copyWith(
                                          color: scheme.onTertiaryContainer,
                                        ),
                                      ),
                                    ],
                                  ),
                                ),
                                const SizedBox(width: 8),
                                FilledButton.tonal(
                                  onPressed: () {
                                    Navigator.of(context).push(
                                      MaterialPageRoute<void>(
                                        builder: (_) => PermissionScreen(
                                            interactionId: interaction.id),
                                      ),
                                    );
                                  },
                                  child: const Text('Review'),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ),
                  ],
                  const SectionHeader('Latest exchange'),
                  if (session.lastPrompt.isEmpty && session.lastAssistant.isEmpty)
                    Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 4),
                      child: Text(
                        'No messages recorded yet.',
                        style: theme.textTheme.bodySmall
                            ?.copyWith(color: scheme.onSurfaceVariant),
                      ),
                    ),
                  if (session.lastPrompt.isNotEmpty) ...[
                    _MessageCard(
                      label: 'YOU',
                      child: SelectableText(
                        session.lastPrompt,
                        style: theme.textTheme.bodyMedium,
                      ),
                    ),
                    const SizedBox(height: 8),
                  ],
                  if (session.lastAssistant.isNotEmpty)
                    _MessageCard(
                      label: 'CLAUDE',
                      child: MarkdownText(session.lastAssistant),
                    ),
                  SectionHeader(
                    'Prompt delivery',
                    trailing: Text(
                      '${prompts.length} total',
                      style: theme.textTheme.bodySmall
                          ?.copyWith(color: scheme.onSurfaceVariant),
                    ),
                  ),
                  if (prompts.isEmpty)
                    Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 4),
                      child: Text(
                        'No prompts submitted from this device yet.',
                        style: theme.textTheme.bodySmall
                            ?.copyWith(color: scheme.onSurfaceVariant),
                      ),
                    )
                  else
                    for (final prompt in prompts.take(10))
                      Padding(
                        padding: const EdgeInsets.only(bottom: 8),
                        child: _PromptCard(
                          prompt: prompt,
                          onRetry: prompt.status == PromptStatus.failed ||
                                  prompt.status == PromptStatus.deliveryUncertain
                              ? () => _retryPrompt(prompt)
                              : null,
                        ),
                      ),
                  SectionHeader(
                    'Activity',
                    trailing: Text(
                      events.isEmpty ? '' : '${events.length} recent events',
                      style: theme.textTheme.bodySmall
                          ?.copyWith(color: scheme.onSurfaceVariant),
                    ),
                  ),
                  if (events.isEmpty)
                    Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 4),
                      child: Text(
                        'Events for this session will appear here.',
                        style: theme.textTheme.bodySmall
                            ?.copyWith(color: scheme.onSurfaceVariant),
                      ),
                    )
                  else
                    for (final event in events.take(60))
                      Card(
                        margin: const EdgeInsets.only(bottom: 8),
                        child: ExpansionTile(
                          tilePadding: const EdgeInsets.symmetric(horizontal: 12),
                          childrenPadding: const EdgeInsets.fromLTRB(12, 0, 12, 12),
                          title: Text(event.summary, style: theme.textTheme.bodySmall),
                          subtitle: Padding(
                            padding: const EdgeInsets.only(top: 4),
                            child: Row(
                              children: [
                                Expanded(
                                  child: Text(
                                    event.kind,
                                    style: theme.textTheme.labelSmall?.copyWith(
                                      fontFamily: 'monospace',
                                      color: scheme.primary,
                                    ),
                                  ),
                                ),
                                Text(
                                  formatRelative(event.ts),
                                  style: theme.textTheme.labelSmall?.copyWith(
                                    color: scheme.onSurfaceVariant,
                                  ),
                                ),
                              ],
                            ),
                          ),
                          children: [
                            Container(
                              width: double.infinity,
                              padding: const EdgeInsets.all(10),
                              decoration: BoxDecoration(
                                color: scheme.surfaceContainerHighest
                                    .withValues(alpha: 0.55),
                                borderRadius: BorderRadius.circular(10),
                              ),
                              child: SelectableText(
                                const JsonEncoder.withIndent('  ').convert({
                                  'seq': event.seq,
                                  'ts_ms': event.tsMs,
                                  if (event.detail != null) 'detail': event.detail,
                                }),
                                style: theme.textTheme.bodySmall
                                    ?.copyWith(fontFamily: 'monospace'),
                              ),
                            ),
                          ],
                        ),
                      ),
                ],
              ),
            ),
          ),
          Container(
            decoration: BoxDecoration(
              color: scheme.surface,
              border: Border(top: BorderSide(color: scheme.outlineVariant)),
            ),
            child: SafeArea(
              top: false,
              child: Padding(
                padding: const EdgeInsets.fromLTRB(12, 10, 12, 10),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    if (_sendError != null) ...[
                      ErrorBanner(_sendError!),
                      const SizedBox(height: 8),
                    ],
                    TextField(
                      key: const Key('session-composer'),
                      controller: _draftController,
                      enabled: !sending,
                      minLines: 1,
                      maxLines: 5,
                      textCapitalization: TextCapitalization.sentences,
                      decoration: InputDecoration(
                        hintText: 'Send a prompt to this session…',
                        prefixIcon: const Icon(Icons.edit_outlined),
                        suffixIcon: Padding(
                          padding: const EdgeInsets.all(6),
                          child: FilledButton.icon(
                            key: const Key('session-send'),
                            onPressed: canSend ? _send : null,
                            icon: sending
                                ? const SizedBox(
                                    width: 15,
                                    height: 15,
                                    child: CircularProgressIndicator(strokeWidth: 2),
                                  )
                                : const Icon(Icons.send, size: 18),
                            label: Text(sending ? 'Sending' : 'Send'),
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(height: 4),
                    Text(
                      'Draft is kept locally. Delivery is confirmed by Claude Code hooks; uncertain prompts are never auto-resent.',
                      style: theme.textTheme.labelSmall
                          ?.copyWith(color: scheme.onSurfaceVariant),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _MessageCard extends StatelessWidget {
  const _MessageCard({required this.label, required this.child});

  final String label;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              label,
              style: theme.textTheme.labelSmall?.copyWith(
                color: scheme.primary,
                fontWeight: FontWeight.w700,
                letterSpacing: 0.5,
              ),
            ),
            const SizedBox(height: 6),
            child,
          ],
        ),
      ),
    );
  }
}

class _PromptCard extends StatelessWidget {
  const _PromptCard({required this.prompt, this.onRetry});

  final PromptRecord prompt;
  final VoidCallback? onRetry;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final uncertain = prompt.status == PromptStatus.deliveryUncertain;
    return Card(
      key: Key('prompt-card-${prompt.id}'),
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                PromptStatusBadge(prompt.status),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    formatRelative(prompt.updatedAt),
                    textAlign: TextAlign.right,
                    style: theme.textTheme.labelSmall
                        ?.copyWith(color: scheme.onSurfaceVariant),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 6),
            Text(
              prompt.prompt,
              maxLines: 4,
              overflow: TextOverflow.ellipsis,
              style: theme.textTheme.bodySmall,
            ),
            if (prompt.error != null) ...[
              const SizedBox(height: 6),
              Text(
                prompt.error!,
                style: theme.textTheme.bodySmall?.copyWith(color: scheme.error),
              ),
            ],
            if (prompt.detail != null && prompt.detail!.isNotEmpty) ...[
              const SizedBox(height: 6),
              Text(
                prompt.detail!,
                style: theme.textTheme.bodySmall
                    ?.copyWith(color: scheme.onSurfaceVariant),
              ),
            ],
            if (uncertain && onRetry != null) ...[
              const SizedBox(height: 8),
              Text(
                'Delivery is uncertain. Check the session before resending.',
                style: theme.textTheme.bodySmall?.copyWith(color: scheme.tertiary),
              ),
            ],
            if (onRetry != null) ...[
              const SizedBox(height: 6),
              Align(
                alignment: Alignment.centerRight,
                child: TextButton.icon(
                  key: Key('prompt-retry-${prompt.id}'),
                  onPressed: onRetry,
                  icon: const Icon(Icons.refresh, size: 16),
                  label: Text(uncertain ? 'Resend as new prompt…' : 'Retry'),
                ),
              ),
            ],
          ],
        ),
      ),
    );
  }
}
