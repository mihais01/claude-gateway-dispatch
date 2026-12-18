import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';

import '../app_scope.dart';
import '../controllers/app_controller.dart';
import '../models/models.dart';
import '../services/api_client.dart';
import '../services/platform_files.dart';
import '../theme.dart';
import '../utils/conversation_merge.dart';
import '../utils/conversation_timeline.dart';
import '../utils/format.dart';
import '../widgets/common.dart';
import '../widgets/conversation.dart';
import 'permission_screen.dart';

class SessionScreen extends StatefulWidget {
  const SessionScreen({super.key, required this.sessionId});

  final String sessionId;

  @override
  State<SessionScreen> createState() => _SessionScreenState();
}

class _SessionScreenState extends State<SessionScreen> with WidgetsBindingObserver {
  final _draftController = TextEditingController();
  final _scrollController = ScrollController();
  AppController? _controller;
  Timer? _pollTimer;
  bool _initialized = false;
  bool _settingProgrammatic = false;
  String? _sendError;
  bool _nearBottom = true;
  bool _firstScrollDone = false;
  int _lastEntryCount = 0;
  bool _conversationStarted = false;
  bool _sessionLookupStarted = false;
  bool _sessionLookupDone = false;
  final List<_StagedAttachment> _stagedAttachments = [];
  int _stagedCounter = 0;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _controller = AppScope.of(context);
    if (!_initialized) {
      _initialized = true;
      _draftController.addListener(_onDraftChanged);
      _scrollController.addListener(_onScroll);
      unawaited(_loadDraft(_controller!));
      unawaited(_ensureSessionLoaded());
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (!_conversationStarted) return;
    if (state == AppLifecycleState.resumed) {
      _startConversation();
    } else if (state == AppLifecycleState.paused ||
        state == AppLifecycleState.inactive ||
        state == AppLifecycleState.hidden) {
      _pollTimer?.cancel();
      _pollTimer = null;
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _pollTimer?.cancel();
    _scrollController.removeListener(_onScroll);
    _scrollController.dispose();
    _draftController.removeListener(_onDraftChanged);
    _draftController.dispose();
    super.dispose();
  }

  Future<void> _ensureSessionLoaded() async {
    final controller = _controller;
    if (controller == null) return;
    if (controller.sessionById(widget.sessionId) != null) {
      _sessionLookupDone = true;
      return;
    }
    if (_sessionLookupStarted) return;
    _sessionLookupStarted = true;
    await controller.refreshSessions();
    if (!mounted) return;
    setState(() => _sessionLookupDone = true);
  }

  void _startConversation() {
    _pollTimer?.cancel();
    final controller = _controller;
    if (controller == null) return;
    unawaited(controller.loadConversation(widget.sessionId));
    unawaited(controller.refreshPrompts(widget.sessionId));
    _pollTimer = Timer.periodic(const Duration(milliseconds: 1500), (_) {
      if (!mounted) return;
      unawaited(_controller?.refreshConversationDelta(widget.sessionId));
    });
  }

  void _onScroll() {
    if (!_scrollController.hasClients) return;
    final position = _scrollController.position;
    _nearBottom = position.pixels <= 120;
    if (position.pixels >= position.maxScrollExtent - 200) {
      final controller = _controller;
      final state = controller?.conversationFor(widget.sessionId);
      if (state != null &&
          state.loaded &&
          state.hasMore &&
          !state.loadingOlder &&
          state.beforeCursor != null) {
        unawaited(controller!.loadOlderConversation(widget.sessionId));
      }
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

  Future<void> _refreshAll() async {
    final controller = _controller;
    if (controller == null) return;
    await Future.wait([
      controller.loadConversation(widget.sessionId),
      controller.refreshSessions(),
      controller.refreshInteractions(),
      controller.refreshPrompts(widget.sessionId),
    ]);
  }

  Future<void> _showAttachmentPicker() async {
    final imagesOnly = await showModalBottomSheet<bool>(
      context: context,
      builder: (sheetContext) => SafeArea(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            ListTile(
              key: const Key('attach-photos'),
              leading: const Icon(Icons.photo_outlined),
              title: const Text('Photos'),
              subtitle: const Text('Pick one or more pictures'),
              onTap: () => Navigator.of(sheetContext).pop(true),
            ),
            ListTile(
              key: const Key('attach-files'),
              leading: const Icon(Icons.insert_drive_file_outlined),
              title: const Text('Files'),
              subtitle: const Text('Any document type'),
              onTap: () => Navigator.of(sheetContext).pop(false),
            ),
          ],
        ),
      ),
    );
    if (imagesOnly == null || !mounted) return;
    await _pickAttachments(imagesOnly: imagesOnly);
  }

  Future<void> _pickAttachments({required bool imagesOnly}) async {
    try {
      final picked = await PlatformFiles.instance.pick(imagesOnly: imagesOnly);
      if (!mounted || picked.isEmpty) return;
      final additions = <_StagedAttachment>[];
      var count = _stagedAttachments.length;
      var totalBytes = _stagedAttachments.fold<int>(
        0,
        (sum, item) => sum + item.size,
      );
      String? error;
      for (final file in picked) {
        if (count >= 5) {
          error = 'At most 5 attachments per prompt';
          break;
        }
        if (file.size <= 0 || file.size > 25 * 1024 * 1024) {
          error = '${file.name} exceeds the 25 MiB limit';
          continue;
        }
        if (totalBytes + file.size > 50 * 1024 * 1024) {
          error = 'Attachments exceed the 50 MiB total limit';
          break;
        }
        additions.add(_StagedAttachment(
          id: 'staged-${_stagedCounter++}',
          path: file.path,
          name: file.name,
          mime: file.mime,
          size: file.size,
        ));
        count++;
        totalBytes += file.size;
      }
      if (!mounted) return;
      setState(() {
        _stagedAttachments.addAll(additions);
        if (error != null) _sendError = error;
      });
    } catch (_) {
      if (!mounted) return;
      setState(() => _sendError = 'Could not open file picker.');
    }
  }

  Future<void> _send() async {
    final controller = _controller;
    if (controller == null) return;
    final text = _draftController.text;
    final staged = List<_StagedAttachment>.from(_stagedAttachments);
    if ((text.trim().isEmpty && staged.isEmpty) ||
        controller.sendingSessions.contains(widget.sessionId)) {
      return;
    }
    setState(() => _sendError = null);
    try {
      final attachmentIds = <String>[];
      for (final item in staged) {
        final bytes = await File(item.path).readAsBytes();
        final uploaded = await controller.uploadAttachment(
          widget.sessionId,
          filename: item.name,
          mediaType: item.mime,
          bytes: bytes,
        );
        attachmentIds.add(uploaded.id);
      }
      await controller.submitPrompt(
        widget.sessionId,
        text,
        attachmentIds: attachmentIds,
      );
      if (!mounted) return;
      _settingProgrammatic = true;
      _draftController.clear();
      _settingProgrammatic = false;
      setState(() => _stagedAttachments.clear());
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Prompt queued for delivery')),
      );
    } on ApiException catch (error) {
      if (!mounted) return;
      if (error.isUnauthorized) return;
      setState(() => _sendError = error.message);
    } catch (_) {
      if (!mounted) return;
      setState(() =>
          _sendError = 'Could not send the prompt. Your draft and attachments were kept.');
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

  Future<void> _archiveSession(Session session) async {
    final controller = _controller;
    if (controller == null) return;
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (dialogContext) => AlertDialog(
        title: const Text('Archive session?'),
        content: Text(
          'This archives "${session.displayName}" in Claude Desktop and removes it from remote lists.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(dialogContext).pop(false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            key: const Key('archive-confirm'),
            onPressed: () => Navigator.of(dialogContext).pop(true),
            child: const Text('Archive'),
          ),
        ],
      ),
    );
    if (confirmed != true || !mounted) return;
    try {
      await controller.archiveSession(session.id);
      if (!mounted) return;
      final messenger = ScaffoldMessenger.of(context);
      Navigator.of(context).maybePop(true);
      messenger.showSnackBar(
        const SnackBar(content: Text('Session archived')),
      );
    } on ApiException catch (error) {
      if (!mounted || error.isUnauthorized) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text(error.message)),
      );
    } catch (_) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Could not archive the session')),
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
            return ListenableBuilder(
              listenable: controller,
              builder: (context, _) {
                final liveSession = controller.sessionById(session.id) ?? session;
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
                          liveSession.displayName,
                          key: const Key('session-notification-sheet-name'),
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
      },
    );
  }

  void _openInteraction(String interactionId) {
    Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) => PermissionScreen(interactionId: interactionId),
      ),
    );
  }

  Future<void> _answerQuestion(
    Interaction interaction,
    Map<String, String> answers,
  ) async {
    final controller = _controller;
    if (controller == null) return;
    await controller.respondQuestion(interaction, answers);
  }

  Future<void> _showSessionInfoSheet(Session session) async {
    final controller = _controller;
    if (controller == null) return;
    await showModalBottomSheet<void>(
      context: context,
      builder: (sheetContext) {
        return ListenableBuilder(
          listenable: controller,
          builder: (context, _) {
            final live = controller.sessionById(session.id) ?? session;
            final theme = Theme.of(context);
            return SafeArea(
              child: Padding(
                key: const Key('session-info-sheet'),
                padding: const EdgeInsets.fromLTRB(16, 16, 16, 16),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Expanded(
                          child: Text(
                            'Session info',
                            style: theme.textTheme.titleMedium
                                ?.copyWith(fontWeight: FontWeight.w700),
                          ),
                        ),
                        SessionStateBadge(live.state),
                      ],
                    ),
                    const SizedBox(height: 10),
                    InfoRow('Name', live.displayName),
                    InfoRow('Session', live.id, monospace: true),
                    InfoRow('Directory', live.cwd, monospace: true),
                    if (live.currentTool != null)
                      InfoRow('Current tool', live.currentTool!, monospace: true),
                    InfoRow('Last activity', formatRelative(live.lastActivity)),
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
        appBar: AppBar(
          title: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              const Text('Session'),
              if (!_sessionLookupDone)
                Text(
                  'Loading…',
                  style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                ),
            ],
          ),
        ),
        body: _sessionLookupDone
            ? const EmptyState(
                icon: Icons.terminal_outlined,
                title: 'Session not found',
                message: 'It may have been removed when the workstation state changed.',
              )
            : const Center(child: CircularProgressIndicator()),
      );
    }
    if (!_conversationStarted) {
      _conversationStarted = true;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _startConversation();
      });
    }
    final conversation = controller.conversationFor(session.id);
    final prompts = controller.promptsFor(session.id);
    final entries = buildConversationEntries(
      items: conversation.items,
      prompts: prompts,
      sessionId: session.id,
    );
    final toolResults = <String, ConversationItem>{
      for (final item in conversation.items)
        if (item.isToolResult && item.toolUseId != null && item.toolUseId!.isNotEmpty)
          item.toolUseId!: item,
    };
    final nodes = buildConversationNodes(
      entries: entries,
      toolResults: toolResults,
      groupActivity: controller.groupConversationActivity,
    );
    final pendingInteractions = controller.interactionsForSession(session.id);
    final sending = controller.sendingSessions.contains(session.id);
    final canSend = (_draftController.text.trim().isNotEmpty ||
            _stagedAttachments.isNotEmpty) &&
        !sending;
    final showProject = session.title.isNotEmpty &&
        session.project.isNotEmpty &&
        session.project != session.title;

    final shouldScrollToBottom = conversation.loaded &&
        nodes.isNotEmpty &&
        (!_firstScrollDone || (_nearBottom && nodes.length > _lastEntryCount));
    if (conversation.loaded) {
      _firstScrollDone = true;
      _lastEntryCount = nodes.length;
    }
    if (shouldScrollToBottom) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted || !_scrollController.hasClients) return;
        _scrollController.jumpTo(0);
      });
    }

    return Scaffold(
      appBar: AppBar(
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              session.displayName,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: theme.textTheme.titleMedium?.copyWith(fontWeight: FontWeight.w700),
            ),
            if (showProject)
              Text(
                session.project,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
              ),
          ],
        ),
        actions: [
          IconButton(
            key: const Key('session-info-btn'),
            tooltip: 'Session info',
            icon: const Icon(Icons.info_outline),
            onPressed: () => _showSessionInfoSheet(session),
          ),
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
          IconButton(
            key: const Key('session-archive-btn'),
            tooltip: 'Archive session',
            icon: const Icon(Icons.archive_outlined),
            onPressed: () => _archiveSession(session),
          ),
        ],
      ),
      body: Column(
        children: [
          Expanded(
            child: _ConversationBody(
              conversation: conversation,
              nodes: nodes,
              toolResults: toolResults,
              sessionId: session.id,
              pendingInteractions: pendingInteractions,
              scrollController: _scrollController,
              onRefresh: _refreshAll,
              onRetryPrompt: _retryPrompt,
              onRetryLoad: () => controller.loadConversation(session.id),
              onOpenInteraction: _openInteraction,
              onAnswerQuestion: _answerQuestion,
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
                    if (_stagedAttachments.isNotEmpty) ...[
                      SizedBox(
                        height: 62,
                        child: ListView(
                          scrollDirection: Axis.horizontal,
                          children: [
                            for (final item in _stagedAttachments)
                              Padding(
                                padding: const EdgeInsets.only(right: 8, bottom: 6),
                                child: _StagedAttachmentChip(
                                  item: item,
                                  onRemove: sending
                                      ? null
                                      : () => setState(() => _stagedAttachments
                                          .removeWhere((entry) => entry.id == item.id)),
                                ),
                              ),
                          ],
                        ),
                      ),
                      const SizedBox(height: 4),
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
                        prefixIcon: IconButton(
                          key: const Key('session-attach'),
                          tooltip: 'Attach photo or file',
                          icon: const Icon(Icons.attach_file),
                          onPressed: sending ? null : _showAttachmentPicker,
                        ),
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

class _ConversationBody extends StatelessWidget {
  const _ConversationBody({
    required this.conversation,
    required this.nodes,
    required this.toolResults,
    required this.sessionId,
    required this.pendingInteractions,
    required this.scrollController,
    required this.onRefresh,
    required this.onRetryPrompt,
    required this.onRetryLoad,
    required this.onOpenInteraction,
    required this.onAnswerQuestion,
  });

  final ConversationState conversation;
  final List<ConversationNode> nodes;
  final Map<String, ConversationItem> toolResults;
  final String sessionId;
  final List<Interaction> pendingInteractions;
  final ScrollController scrollController;
  final Future<void> Function() onRefresh;
  final void Function(PromptRecord prompt) onRetryPrompt;
  final VoidCallback onRetryLoad;
  final void Function(String interactionId) onOpenInteraction;
  final Future<void> Function(
    Interaction interaction,
    Map<String, String> answers,
  ) onAnswerQuestion;

  @override
  Widget build(BuildContext context) {
    if (!conversation.loaded && conversation.error == null) {
      return const Center(child: CircularProgressIndicator());
    }
    if (!conversation.loaded && conversation.error != null) {
      return RefreshIndicator(
        onRefresh: onRefresh,
        child: ListView(
          physics: const AlwaysScrollableScrollPhysics(),
          children: [
            const SizedBox(height: 80),
            EmptyState(
              icon: Icons.cloud_off_outlined,
              title: 'Could not load conversation',
              message: conversation.error,
            ),
            Center(
              child: TextButton(
                key: const Key('conversation-retry-load'),
                onPressed: onRetryLoad,
                child: const Text('Retry'),
              ),
            ),
          ],
        ),
      );
    }
    if (conversation.loaded && !conversation.available) {
      return RefreshIndicator(
        onRefresh: onRefresh,
        child: ListView(
          key: const Key('conversation-list'),
          physics: const AlwaysScrollableScrollPhysics(),
          children: const [
            SizedBox(height: 80),
            EmptyState(
              icon: Icons.chat_bubble_outline,
              title: 'Conversation unavailable',
              message: 'This session does not have a readable transcript yet.',
            ),
          ],
        ),
      );
    }
    final inlineInteractionIds = <String>{};
    for (final item in conversation.items) {
      if (!item.isAssistantMessage) continue;
      for (final block in item.blocks) {
        if (block.type != 'tool_use') continue;
        final match = pendingInteractionForToolUse(
          toolName: block.name,
          input: block.input,
          interactions: pendingInteractions,
        );
        if (match != null) inlineInteractionIds.add(match.id);
      }
    }
    final bottomPending = pendingInteractions
        .where((interaction) => !inlineInteractionIds.contains(interaction.id))
        .toList(growable: false);
    final hasOlderIndicator = conversation.hasMore || conversation.loadingOlder;
    final itemCount = bottomPending.length + nodes.length + (hasOlderIndicator ? 1 : 0);
    if (nodes.isEmpty && bottomPending.isEmpty) {
      return RefreshIndicator(
        onRefresh: onRefresh,
        child: ListView(
          key: const Key('conversation-list'),
          physics: const AlwaysScrollableScrollPhysics(),
          children: const [
            SizedBox(height: 80),
            EmptyState(
              icon: Icons.chat_bubble_outline,
              title: 'No messages yet',
              message: 'Send a prompt below to start the conversation.',
            ),
          ],
        ),
      );
    }
    return RefreshIndicator(
      onRefresh: onRefresh,
      child: ListView.builder(
        key: const Key('conversation-list'),
        controller: scrollController,
        reverse: true,
        physics: const AlwaysScrollableScrollPhysics(),
        padding: const EdgeInsets.fromLTRB(14, 10, 14, 12),
        itemCount: itemCount,
        findChildIndexCallback: (key) {
          if (key is! ValueKey<String>) return null;
          final value = key.value;
          if (value.startsWith('pending-')) {
            final id = value.substring('pending-'.length);
            final pendingIndex = bottomPending.indexWhere((item) => item.id == id);
            return pendingIndex < 0 ? null : pendingIndex;
          }
          if (value.startsWith('node-')) {
            final nodeIndex = nodes.indexWhere((node) => 'node-${node.id}' == value);
            if (nodeIndex < 0) return null;
            return bottomPending.length + (nodes.length - 1 - nodeIndex);
          }
          if (value == 'older-indicator') {
            return bottomPending.length + nodes.length;
          }
          return null;
        },
        itemBuilder: (context, index) {
          if (index < bottomPending.length) {
            return _PendingInteractionCard(
              key: ValueKey('pending-${bottomPending[index].id}'),
              interaction: bottomPending[index],
              onReview: () => onOpenInteraction(bottomPending[index].id),
            );
          }
          final entryIndex = index - bottomPending.length;
          if (entryIndex < nodes.length) {
            final node = nodes[nodes.length - 1 - entryIndex];
            return ConversationNodeTile(
              key: ValueKey('node-${node.id}'),
              node: node,
              toolResults: toolResults,
              sessionId: sessionId,
              pendingInteractions: pendingInteractions,
              onRetryPrompt: onRetryPrompt,
              onOpenInteraction: onOpenInteraction,
              onAnswerQuestion: onAnswerQuestion,
            );
          }
          if (conversation.loadingOlder) {
            return const Padding(
              key: ValueKey('older-indicator'),
              padding: EdgeInsets.symmetric(vertical: 12),
              child: Center(
                child: SizedBox(
                  width: 18,
                  height: 18,
                  child: CircularProgressIndicator(strokeWidth: 2),
                ),
              ),
            );
          }
          return Padding(
            key: const ValueKey('older-indicator'),
            padding: const EdgeInsets.symmetric(vertical: 8),
            child: Center(
              child: Text(
                'Scroll up to load older messages',
                style: Theme.of(context).textTheme.labelSmall?.copyWith(
                      color: Theme.of(context).colorScheme.onSurfaceVariant,
                    ),
              ),
            ),
          );
        },
      ),
    );
  }
}

class _PendingInteractionCard extends StatelessWidget {
  const _PendingInteractionCard({
    super.key,
    required this.interaction,
    required this.onReview,
  });

  final Interaction interaction;
  final VoidCallback onReview;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    return Padding(
      padding: const EdgeInsets.only(top: 4, bottom: 8),
      child: Card(
        color: scheme.tertiaryContainer,
        child: Padding(
          padding: const EdgeInsets.all(12),
          child: Row(
            children: [
              Icon(Icons.gpp_maybe_outlined, color: scheme.onTertiaryContainer),
              const SizedBox(width: 10),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      interaction.isQuestion
                          ? 'Question from Claude'
                          : interaction.kind == 'plan'
                              ? 'Plan approval needed'
                              : 'Permission needed · ${interaction.toolName}',
                      style: theme.textTheme.titleSmall?.copyWith(
                        color: scheme.onTertiaryContainer,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                    Text(
                      interaction.displaySummary,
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
                key: Key('conversation-review-${interaction.id}'),
                onPressed: onReview,
                child: const Text('Review'),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _StagedAttachment {
  const _StagedAttachment({
    required this.id,
    required this.path,
    required this.name,
    required this.mime,
    required this.size,
  });

  final String id;
  final String path;
  final String name;
  final String mime;
  final int size;
}

class _StagedAttachmentChip extends StatelessWidget {
  const _StagedAttachmentChip({required this.item, required this.onRemove});

  final _StagedAttachment item;
  final VoidCallback? onRemove;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final palette = CrcPalette.of(context);
    final isImage = item.mime.startsWith('image/');
    return Container(
      key: Key('staged-attachment-${item.id}'),
      width: 190,
      padding: const EdgeInsets.fromLTRB(8, 6, 4, 6),
      decoration: BoxDecoration(
        color: palette.surface2,
        borderRadius: BorderRadius.circular(10),
        border: Border.all(color: palette.border),
      ),
      child: Row(
        children: [
          ClipRRect(
            borderRadius: BorderRadius.circular(6),
            child: isImage
                ? Image.file(
                    File(item.path),
                    width: 38,
                    height: 38,
                    fit: BoxFit.cover,
                    errorBuilder: (_, _, _) => SizedBox(
                      width: 38,
                      height: 38,
                      child: Icon(Icons.image_outlined,
                          size: 20, color: scheme.onSurfaceVariant),
                    ),
                  )
                : SizedBox(
                    width: 38,
                    height: 38,
                    child: Icon(Icons.description_outlined,
                        size: 20, color: scheme.onSurfaceVariant),
                  ),
          ),
          const SizedBox(width: 6),
          Expanded(
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  item.name,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.labelSmall
                      ?.copyWith(fontWeight: FontWeight.w600),
                ),
                Text(
                  _stagedSize(item.size),
                  style: theme.textTheme.labelSmall
                      ?.copyWith(color: scheme.onSurfaceVariant),
                ),
              ],
            ),
          ),
          IconButton(
            key: Key('attachment-remove-${item.id}'),
            tooltip: 'Remove attachment',
            icon: const Icon(Icons.close, size: 16),
            visualDensity: VisualDensity.compact,
            onPressed: onRemove,
          ),
        ],
      ),
    );
  }
}

String _stagedSize(int bytes) {
  if (bytes < 1024) return '$bytes B';
  if (bytes < 1024 * 1024) return '${(bytes / 1024).toStringAsFixed(1)} KB';
  return '${(bytes / (1024 * 1024)).toStringAsFixed(1)} MB';
}
