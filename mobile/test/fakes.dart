import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:http/http.dart' as http;
import 'package:http/testing.dart';

import 'package:claude_remote_control/models/models.dart';
import 'package:claude_remote_control/services/realtime_client.dart';
import 'package:claude_remote_control/services/storage.dart';

class MemoryCredentialStore implements CredentialStore {
  final Map<String, String> tokens = {};

  @override
  Future<String?> readToken(String workstationId) async => tokens[workstationId];

  @override
  Future<void> writeToken(String workstationId, String token) async {
    tokens[workstationId] = token;
  }

  @override
  Future<void> deleteToken(String workstationId) async {
    tokens.remove(workstationId);
  }
}

class MemoryPreferencesStore implements PreferencesStore {
  final Map<String, String> values = {};

  @override
  Future<String?> getString(String key) async => values[key];

  @override
  Future<void> setString(String key, String value) async {
    values[key] = value;
  }

  @override
  Future<void> remove(String key) async {
    values.remove(key);
  }
}

class RealtimeConnectCall {
  const RealtimeConnectCall(this.baseUrl, this.token, this.since);
  final String baseUrl;
  final String token;
  final int since;
}

class FakeRealtimeClient implements RealtimeClient {
  FakeRealtimeClient({this.autoConnect = true});

  final bool autoConnect;
  final _messages = StreamController<RealtimeMessage>.broadcast();
  final _states = StreamController<RealtimeConnectionState>.broadcast();
  final List<RealtimeConnectCall> connectCalls = [];
  RealtimeConnectionState _state = RealtimeConnectionState.disconnected;
  int pingCount = 0;
  int disconnectCalls = 0;
  bool disposed = false;

  @override
  Stream<RealtimeMessage> get messages => _messages.stream;

  @override
  Stream<RealtimeConnectionState> get states => _states.stream;

  @override
  RealtimeConnectionState get state => _state;

  void _setState(RealtimeConnectionState next) {
    if (_state == next) return;
    _state = next;
    if (!_states.isClosed) _states.add(next);
  }

  @override
  void connect({required String baseUrl, required String token, required int since}) {
    connectCalls.add(RealtimeConnectCall(baseUrl, token, since));
    if (autoConnect) {
      _setState(RealtimeConnectionState.connecting);
      _setState(RealtimeConnectionState.connected);
    } else {
      _setState(RealtimeConnectionState.connecting);
    }
  }

  void emitDisconnected() {
    _state = RealtimeConnectionState.disconnected;
    if (!_states.isClosed) _states.add(RealtimeConnectionState.disconnected);
  }

  void emitConnected() => _setState(RealtimeConnectionState.connected);

  void emitMessage(RealtimeMessage message) {
    if (!_messages.isClosed) _messages.add(message);
  }

  void emitSnapshot(Snapshot snapshot) => emitMessage(SnapshotMessage(snapshot));

  void emitEvent(EventRecord event) => emitMessage(RealtimeEventMessage(event));

  void emitRevoked() {
    _setState(RealtimeConnectionState.revoked);
    emitMessage(const RealtimeRevokedMessage());
  }

  @override
  void disconnect({bool notify = false}) {
    disconnectCalls++;
    if (notify) {
      _setState(RealtimeConnectionState.disconnected);
    } else if (_state != RealtimeConnectionState.revoked) {
      _state = RealtimeConnectionState.disconnected;
    }
  }

  @override
  void sendPing() {
    pingCount++;
  }

  @override
  Future<void> dispose() async {
    disposed = true;
    await _messages.close();
    await _states.close();
  }
}

class LoggedRequest {
  const LoggedRequest(
    this.method,
    this.url,
    this.body,
    this.headers, {
    this.bodyBytes = const [],
  });
  final String method;
  final String url;
  final String body;
  final Map<String, String> headers;
  final List<int> bodyBytes;
}

Map<String, dynamic> attachmentToJson(AttachmentInfo attachment) => {
      'id': attachment.id,
      'session_id': attachment.sessionId,
      'filename': attachment.filename,
      'media_type': attachment.mediaType,
      'size_bytes': attachment.sizeBytes,
      'sha256': attachment.sha256,
      'created_at': attachment.createdAt.millisecondsSinceEpoch,
      'expires_at': attachment.expiresAt.millisecondsSinceEpoch,
    };

Map<String, dynamic> sessionToJson(Session session) => {
      'id': session.id,
      'title': session.title,
      'project': session.project,
      'cwd': session.cwd,
      'state': switch (session.state) {
        SessionState.starting => 'STARTING',
        SessionState.idle => 'IDLE',
        SessionState.running => 'RUNNING',
        SessionState.waitingForPermission => 'WAITING_FOR_PERMISSION',
        SessionState.waitingForUserInput => 'WAITING_FOR_USER_INPUT',
        SessionState.waitingForPlanApproval => 'WAITING_FOR_PLAN_APPROVAL',
        SessionState.completed => 'COMPLETED',
        SessionState.failed => 'FAILED',
        SessionState.interrupted => 'INTERRUPTED',
        SessionState.disconnected => 'DISCONNECTED',
        SessionState.closed => 'CLOSED',
        SessionState.unknown => 'UNKNOWN',
      },
      'created_at': session.createdAt.millisecondsSinceEpoch,
      'last_activity': session.lastActivity.millisecondsSinceEpoch,
      'last_prompt': session.lastPrompt,
      'last_assistant': session.lastAssistant,
      'current_tool': session.currentTool,
      'pending_interaction': session.pendingInteraction == null
          ? null
          : {
              'id': session.pendingInteraction!.id,
              'kind': session.pendingInteraction!.kind,
              'tool_name': session.pendingInteraction!.toolName,
              'summary': session.pendingInteraction!.summary,
              'created_at': session.pendingInteraction!.createdAt.millisecondsSinceEpoch,
              'expires_at': session.pendingInteraction!.expiresAt.millisecondsSinceEpoch,
            },
    };

Map<String, dynamic> interactionToJson(Interaction interaction) => {
      'id': interaction.id,
      'session_id': interaction.sessionId,
      'project': interaction.project,
      'session_title': interaction.sessionTitle,
      'kind': interaction.kind,
      'tool_name': interaction.toolName,
      'tool_input': interaction.toolInput,
      'permission_suggestions': interaction.permissionSuggestions,
      'summary': interaction.summary,
      'created_at': interaction.createdAt.millisecondsSinceEpoch,
      'expires_at': interaction.expiresAt.millisecondsSinceEpoch,
      'status': interaction.status.label,
      'resolved_at': interaction.resolvedAt?.millisecondsSinceEpoch,
      'resolved_by': interaction.resolvedBy,
      'resolved_by_name': interaction.resolvedByName,
      'decision_message': interaction.decisionMessage,
    };

Map<String, dynamic> promptToJson(PromptRecord prompt) => {
      'id': prompt.id,
      'session_id': prompt.sessionId,
      'client_request_id': prompt.clientRequestId,
      'prompt': prompt.prompt,
      'status': prompt.status.label.replaceAll(' ', '_'),
      'created_at': prompt.createdAt.millisecondsSinceEpoch,
      'updated_at': prompt.updatedAt.millisecondsSinceEpoch,
      'submitted_at': prompt.submittedAt?.millisecondsSinceEpoch,
      'confirmed_at': prompt.confirmedAt?.millisecondsSinceEpoch,
      'claude_prompt_id': prompt.claudePromptId,
      'error': prompt.error,
      'detail': prompt.detail,
      if (prompt.attachments.isNotEmpty)
        'attachments': prompt.attachments.map(attachmentToJson).toList(),
    };

Map<String, dynamic> conversationBlockToJson(ConversationBlock block) => {
      'type': block.type,
      if (block.type == 'text' || block.type == 'thinking') 'text': block.text,
      if (block.type == 'text' || block.type == 'thinking')
        'truncated': block.truncated,
      if (block.type == 'image' || block.type == 'document')
        'media_type': block.mediaType,
      if (block.mediaId != null) 'media_id': block.mediaId,
      if (block.byteSize != null) 'byte_size': block.byteSize,
      if (block.type == 'document') 'name': block.name,
      if (block.type == 'tool_use') 'id': block.id,
      if (block.type == 'tool_use') 'name': block.name,
      if (block.type == 'tool_use') 'input': block.input,
    };

Map<String, dynamic> conversationItemToJson(ConversationItem item) => {
      'kind': item.kind,
      'id': item.id,
      'ts_ms': item.tsMs,
      if (item.messageId != null) 'message_id': item.messageId,
      if (!item.isToolResult)
        'blocks': item.blocks.map(conversationBlockToJson).toList(),
      if (item.isToolResult) 'tool_use_id': item.toolUseId,
      if (item.isToolResult) 'content': item.content,
      if (item.isToolResult) 'is_error': item.isError,
      if (item.isToolResult) 'truncated': item.truncated,
      if (item.isToolResult) 'image_count': item.imageCount,
      if (item.isToolResult && item.media.isNotEmpty)
        'media': item.media
            .map((ref) => {
                  'id': ref.id,
                  if (ref.mediaType != null) 'media_type': ref.mediaType,
                  if (ref.name != null) 'name': ref.name,
                  if (ref.byteSize != null) 'byte_size': ref.byteSize,
                })
            .toList(),
    };

class FakeBackend {
  FakeBackend({this.baseUrl = 'http://workstation.test:8787'});

  final String baseUrl;
  String pairCode = 'ABCD-EFGH';
  String pairedToken = 'paired-token';
  String deviceId = 'device-1';
  String? validToken;
  bool networkDown = false;
  int cursor = 0;

  String authDeviceId = 'device-1';
  String authDeviceName = 'Pixel test';
  String authDeviceToken = 'paired-token';

  List<Session> sessions = [];
  List<Interaction> interactions = [];
  final Map<String, List<AttachmentInfo>> attachments = {};
  final Map<String, Uint8List> attachmentBytes = {};
  final Map<String, Uint8List> mediaBytes = {};
  int? nextUploadStatus;
  String? nextUploadMessage;
  int _attachmentCounter = 0;
  Map<String, List<PromptRecord>> prompts = {};
  Map<String, List<ConversationItem>> conversations = {};
  bool conversationAvailable = true;
  int? nextConversationErrorStatus;
  String? nextConversationErrorMessage;
  int conversationCalls = 0;
  int conversationBeforeCalls = 0;
  int conversationAfterCalls = 0;
  List<PublicDevice> devices = [];
  HealthStatus health = const HealthStatus(
    status: 'ok',
    database: 'ok',
    version: '0.0.1',
    api: 'v1',
    uptimeMs: 12345,
  );

  PromptStatus nextPromptStatus = PromptStatus.queued;
  Duration? respondDelay;
  int? nextRespondStatus;
  String? nextRespondMessage;
  bool allowQuestionAnswers = false;

  final List<LoggedRequest> requests = [];
  final List<Map<String, dynamic>> respondBodies = [];
  final List<Map<String, dynamic>> promptBodies = [];
  List<String> projects = [];
  String? projectsError;
  bool createSessionPending = false;
  String? createSessionError;
  int createSessionCalls = 0;
  String createdSessionId = 'session-new';
  int archiveCalls = 0;
  String? archiveError;
  final List<Map<String, dynamic>> createSessionBodies = [];
  int pairCalls = 0;
  int _promptCounter = 0;

  bool notificationProviderConfigured = true;
  String notificationProvider = 'capture';
  final Map<String, dynamic> notificationSettings = {
    'enabled': true,
    'privacy_safe_content': true,
    'include_project_name': false,
    'quiet_hours_enabled': false,
    'quiet_hours_start_minutes': 1320,
    'quiet_hours_end_minutes': 420,
    'quiet_hours_bypass_urgent': true,
    'permission_reminder_ms': 60000,
  };
  final Map<String, Map<String, bool>> sessionNotificationPrefs = {};
  int testNotificationCalls = 0;
  bool failTestNotification = false;

  http.Client client() => MockClient(handle);

  Future<http.Response> handle(http.Request request) => _handle(request);

  Future<http.Response> _handle(http.Request request) async {
    requests.add(LoggedRequest(
      request.method,
      request.url.toString(),
      utf8.decode(request.bodyBytes, allowMalformed: true),
      Map<String, String>.from(request.headers),
      bodyBytes: request.bodyBytes,
    ));
    if (networkDown) {
      throw const SocketException('network down');
    }
    final path = request.url.path;
    final method = request.method;

    if (method == 'GET' && path == '/api/v1/health') {
      return _json({
        'status': health.status,
        'service': 'claude-remote-control',
        'version': health.version,
        'api': health.api,
        'database': health.database,
        'uptime_ms': health.uptimeMs,
      });
    }
    if (method == 'POST' && path == '/api/v1/pair/complete') {
      pairCalls++;
      final body = _decode(request.body);
      String normalize(String value) =>
          value.replaceAll(RegExp(r'[^A-Za-z0-9]'), '').toUpperCase();
      if (normalize(body['code']?.toString() ?? '') != normalize(pairCode)) {
        return _json(
          {'error': 'invalid_or_expired_code', 'message': 'pairing code is invalid or expired'},
          400,
        );
      }
      validToken = pairedToken;
      return _json({
        'device_id': deviceId,
        'device_name': body['device_name'],
        'token_type': 'Bearer',
        'token': pairedToken,
      });
    }

    if (!_authorized(request)) {
      return _json(
        {'error': 'unauthorized', 'message': 'device authentication required'},
        401,
      );
    }

    if (method == 'GET' && path == '/api/v1/auth/status') {
      return _json({
        'authenticated': true,
        'local': false,
        'device_id': authDeviceId,
        'device_name': authDeviceName,
      });
    }
    if (method == 'GET' && path == '/api/v1/sessions') {
      return _json({
        'sessions': sessions.map(sessionToJson).toList(),
        'cursor': cursor,
      });
    }
    if (method == 'GET' && path == '/api/v1/projects') {
      if (projectsError != null) {
        return _json(
          {'error': 'automation_unavailable', 'message': projectsError},
          503,
        );
      }
      return _json({'projects': projects});
    }
    if (method == 'POST' && path == '/api/v1/sessions') {
      createSessionCalls++;
      final body = _decode(request.body);
      createSessionBodies.add(body);
      if (createSessionError != null) {
        return _json(
          {'error': 'automation_failed', 'message': createSessionError},
          502,
        );
      }
      if (createSessionPending) {
        return _json({
          'status': 'pending',
          'creation_id': 'creation-pending',
          'detail': 'awaiting hooks',
        }, 202);
      }
      final now = DateTime.now();
      final created = Session(
        id: createdSessionId,
        title: 'New session',
        project: body['project']?.toString() ?? '',
        cwd: '/work/${body['project']}',
        state: SessionState.idle,
        createdAt: now,
        lastActivity: now,
        lastPrompt: body['prompt']?.toString() ?? '',
        lastAssistant: '',
        currentTool: null,
        pendingInteraction: null,
      );
      sessions.add(created);
      return _json({
        'status': 'created',
        'creation_id': 'creation-1',
        'session': sessionToJson(created),
      }, 201);
    }
    final archiveMatch =
        RegExp(r'^/api/v1/sessions/([^/]+)/archive$').firstMatch(path);
    if (method == 'POST' && archiveMatch != null) {
      archiveCalls++;
      final id = Uri.decodeComponent(archiveMatch.group(1)!);
      final index = sessions.indexWhere((session) => session.id == id);
      if (index < 0) {
        return _json(
          {'error': 'session_not_found', 'message': 'session not found'},
          404,
        );
      }
      if (archiveError != null) {
        return _json(
          {'error': 'archive_failed', 'message': archiveError},
          502,
        );
      }
      final archived = sessions.removeAt(index);
      return _json({
        'status': 'archived',
        'session': sessionToJson(archived),
      });
    }
    if (method == 'GET' && path == '/api/v1/interactions') {
      final status = request.url.queryParameters['status'] ?? 'all';
      final filtered = interactions.where((interaction) {
        if (status == 'pending') return interaction.isPending;
        if (status == 'resolved') return !interaction.isPending;
        return true;
      });
      return _json({
        'interactions': filtered.map(interactionToJson).toList(),
      });
    }
    final respondMatch = RegExp(r'^/api/v1/interactions/([^/]+)/respond$').firstMatch(path);
    if (method == 'POST' && respondMatch != null) {
      if (respondDelay != null) await Future<void>.delayed(respondDelay!);
      final body = _decode(request.body);
      respondBodies.add(body);
      final id = Uri.decodeComponent(respondMatch.group(1)!);
      if (nextRespondStatus != null) {
        final override = nextRespondStatus!;
        final message = nextRespondMessage ?? 'request failed';
        nextRespondStatus = null;
        nextRespondMessage = null;
        return _json({'error': 'http_$override', 'message': message}, override);
      }
      final index = interactions.indexWhere((item) => item.id == id);
      if (index < 0) {
        return _json({'error': 'interaction_not_found', 'message': 'interaction not found'}, 404);
      }
      final existing = interactions[index];
      final action = body['action'];
      final sessionId = body['session_id'];
      if (existing.sessionId != sessionId) {
        return _json({'error': 'session_mismatch', 'message': 'interaction does not belong to that session'}, 403);
      }
      if (!existing.isPending) {
        return _json({'error': 'interaction_not_pending', 'message': 'interaction is already resolved'}, 409);
      }
      if (action != 'approve' && action != 'reject' &&
          !(action == 'revise' && existing.kind == 'plan')) {
        if (action == 'answer' && allowQuestionAnswers) {
          final updated = Interaction(
            id: existing.id,
            sessionId: existing.sessionId,
            project: existing.project,
            sessionTitle: existing.sessionTitle,
            kind: existing.kind,
            toolName: existing.toolName,
            toolInput: existing.toolInput,
            permissionSuggestions: existing.permissionSuggestions,
            summary: existing.summary,
            createdAt: existing.createdAt,
            expiresAt: existing.expiresAt,
            status: InteractionStatus.approved,
            resolvedAt: DateTime.now(),
            resolvedBy: authDeviceId,
            resolvedByName: authDeviceName,
            decisionMessage: null,
          );
          interactions[index] = updated;
          return _json({'interaction': interactionToJson(updated)});
        }
        return _json(
          {'error': 'invalid_action', 'message': 'action must be approve or reject'},
          400,
        );
      }
      final updated = Interaction(
        id: existing.id,
        sessionId: existing.sessionId,
        project: existing.project,
        sessionTitle: existing.sessionTitle,
        kind: existing.kind,
        toolName: existing.toolName,
        toolInput: existing.toolInput,
        permissionSuggestions: existing.permissionSuggestions,
        summary: existing.summary,
        createdAt: existing.createdAt,
        expiresAt: existing.expiresAt,
        status: action == 'approve' ? InteractionStatus.approved : InteractionStatus.rejected,
        resolvedAt: DateTime.now(),
        resolvedBy: authDeviceId,
        resolvedByName: authDeviceName,
        decisionMessage: action == 'reject' || action == 'revise'
            ? body['message'] as String?
            : null,
      );
      interactions[index] = updated;
      return _json({'interaction': interactionToJson(updated)});
    }

    final conversationMatch =
        RegExp(r'^/api/v1/sessions/([^/]+)/conversation$').firstMatch(path);
    if (method == 'GET' && conversationMatch != null) {
      conversationCalls++;
      if (nextConversationErrorStatus != null) {
        final status = nextConversationErrorStatus!;
        final message = nextConversationErrorMessage ?? 'conversation error';
        nextConversationErrorStatus = null;
        nextConversationErrorMessage = null;
        return _json({
          'error': status == 409 ? 'cursor_stale' : 'http_$status',
          'message': message,
        }, status);
      }
      final sessionId = Uri.decodeComponent(conversationMatch.group(1)!);
      final all = conversations[sessionId] ?? const <ConversationItem>[];
      final limit = int.tryParse(request.url.queryParameters['limit'] ?? '') ?? 50;
      final before = request.url.queryParameters['before'];
      final after = request.url.queryParameters['after'];
      final available = conversationAvailable;
      int cursorIndex(String cursor) =>
          int.tryParse(cursor.replaceFirst('idx:', '')) ?? 0;
      var start = 0;
      var end = all.length;
      var hasMore = false;
      if (!available) {
        start = 0;
        end = 0;
      } else if (before != null) {
        conversationBeforeCalls++;
        end = cursorIndex(before).clamp(0, all.length);
        start = (end - limit).clamp(0, end);
        hasMore = start > 0;
      } else if (after != null) {
        conversationAfterCalls++;
        start = cursorIndex(after).clamp(0, all.length);
        end = (start + limit).clamp(0, all.length);
        hasMore = end < all.length;
      } else {
        start = (all.length - limit).clamp(0, all.length);
        end = all.length;
        hasMore = start > 0;
      }
      final pageItems = available && start < end
          ? all.sublist(start, end)
          : const <ConversationItem>[];
      return _json({
        'session_id': sessionId,
        'available': available,
        'items': pageItems.map(conversationItemToJson).toList(),
        'has_more': hasMore,
        'before_cursor': available && start > 0 ? 'idx:$start' : null,
        'after_cursor': available ? 'idx:$end' : null,
      });
    }
    final uploadMatch =
        RegExp(r'^/api/v1/sessions/([^/]+)/attachments$').firstMatch(path);
    if (method == 'POST' && uploadMatch != null) {
      if (nextUploadStatus != null) {
        final status = nextUploadStatus!;
        final message = nextUploadMessage ?? 'upload failed';
        nextUploadStatus = null;
        nextUploadMessage = null;
        return _json({'error': 'upload_failed', 'message': message}, status);
      }
      final sessionId = Uri.decodeComponent(uploadMatch.group(1)!);
      if (!sessions.any((session) => session.id == sessionId)) {
        return _json({'error': 'session_not_found', 'message': 'session not found'}, 404);
      }
      final bytes = request.bodyBytes;
      if (bytes.isEmpty) {
        return _json(
          {'error': 'invalid_attachment', 'message': 'attachment must not be empty'},
          400,
        );
      }
      final now = DateTime.now();
      final info = AttachmentInfo(
        id: 'attachment-${++_attachmentCounter}',
        sessionId: sessionId,
        filename: request.url.queryParameters['filename'] ?? 'file',
        mediaType: request.headers['content-type'] ?? 'application/octet-stream',
        sizeBytes: bytes.length,
        sha256: 'synthetic-sha256',
        createdAt: now,
        expiresAt: now.add(const Duration(days: 7)),
      );
      attachments.putIfAbsent(sessionId, () => []).add(info);
      attachmentBytes[info.id] = bytes;
      return _json({'attachment': attachmentToJson(info)}, 201);
    }
    final attachmentMatch = RegExp(
      r'^/api/v1/sessions/([^/]+)/attachments/([^/]+)$',
    ).firstMatch(path);
    if (method == 'GET' && attachmentMatch != null) {
      final sessionId = Uri.decodeComponent(attachmentMatch.group(1)!);
      final id = Uri.decodeComponent(attachmentMatch.group(2)!);
      final list = attachments[sessionId] ?? const <AttachmentInfo>[];
      AttachmentInfo? info;
      for (final item in list) {
        if (item.id == id) info = item;
      }
      final bytes = attachmentBytes[id];
      if (info == null || bytes == null) {
        return _json(
          {'error': 'attachment_not_found', 'message': 'attachment not found'},
          404,
        );
      }
      return http.Response.bytes(
        bytes,
        200,
        headers: {'content-type': info.mediaType},
      );
    }
    final mediaMatch =
        RegExp(r'^/api/v1/sessions/([^/]+)/media/([^/]+)$').firstMatch(path);
    if (method == 'GET' && mediaMatch != null) {
      final id = Uri.decodeComponent(mediaMatch.group(2)!);
      final bytes = mediaBytes[id];
      if (bytes == null) {
        return _json({'error': 'media_not_found', 'message': 'media not found'}, 404);
      }
      return http.Response.bytes(
        bytes,
        200,
        headers: {'content-type': 'application/octet-stream'},
      );
    }
    final promptsMatch = RegExp(r'^/api/v1/sessions/([^/]+)/prompts$').firstMatch(path);
    if (promptsMatch != null) {
      final sessionId = Uri.decodeComponent(promptsMatch.group(1)!);
      if (method == 'GET') {
        return _json({
          'prompts': (prompts[sessionId] ?? const <PromptRecord>[])
              .map(promptToJson)
              .toList(),
        });
      }
      if (method == 'POST') {
        final body = _decode(request.body);
        promptBodies.add(body);
        final text = (body['prompt'] as String?) ?? '';
        final attachmentIds = (body['attachment_ids'] as List? ?? const [])
            .map((item) => item.toString())
            .toList();
        if (text.trim().isEmpty && attachmentIds.isEmpty) {
          return _json({'error': 'invalid_prompt', 'message': 'prompt must not be empty'}, 400);
        }
        if (attachmentIds.length > 5) {
          return _json(
            {'error': 'invalid_attachment', 'message': 'at most 5 attachments are allowed per prompt'},
            400,
          );
        }
        final attached = <AttachmentInfo>[];
        for (final id in attachmentIds) {
          final list = attachments[sessionId] ?? const <AttachmentInfo>[];
          AttachmentInfo? match;
          for (final item in list) {
            if (item.id == id) match = item;
          }
          if (match == null) {
            return _json(
              {'error': 'attachment_not_found', 'message': 'attachment not found'},
              404,
            );
          }
          attached.add(match);
        }
        final requestId = body['client_request_id'] as String?;
        final list = prompts.putIfAbsent(sessionId, () => []);
        if (requestId != null) {
          for (final existing in list) {
            if (existing.clientRequestId == requestId) {
              return _json({'prompt': promptToJson(existing), 'deduplicated': true});
            }
          }
        }
        final now = DateTime.now();
        final record = PromptRecord(
          id: 'prompt-${++_promptCounter}',
          sessionId: sessionId,
          clientRequestId: requestId,
          prompt: text.trim().isEmpty
              ? 'Please inspect the attached file(s).'
              : text,
          status: nextPromptStatus,
          createdAt: now,
          updatedAt: now,
          submittedAt: null,
          confirmedAt: null,
          claudePromptId: null,
          error: null,
          detail: null,
          attachments: attached,
        );
        list.insert(0, record);
        return _json({'prompt': promptToJson(record), 'deduplicated': false}, 202);
      }
    }
    final promptMatch = RegExp(r'^/api/v1/prompts/([^/]+)$').firstMatch(path);
    if (method == 'GET' && promptMatch != null) {
      final id = Uri.decodeComponent(promptMatch.group(1)!);
      for (final list in prompts.values) {
        for (final prompt in list) {
          if (prompt.id == id) {
            return _json({'prompt': promptToJson(prompt)});
          }
        }
      }
      return _json({'error': 'prompt_not_found', 'message': 'prompt not found'}, 404);
    }
    if (method == 'GET' && path == '/api/v1/notifications/settings') {
      return _json(_notificationSettingsResponse());
    }
    if (method == 'PUT' && path == '/api/v1/notifications/settings') {
      final body = _decode(request.body);
      for (final key in [
        'enabled',
        'privacy_safe_content',
        'include_project_name',
        'quiet_hours_enabled',
        'quiet_hours_start_minutes',
        'quiet_hours_end_minutes',
        'quiet_hours_bypass_urgent',
        'permission_reminder_ms',
      ]) {
        if (body.containsKey(key)) notificationSettings[key] = body[key];
      }
      return _json(_notificationSettingsResponse());
    }
    final sessionNotificationsMatch =
        RegExp(r'^/api/v1/sessions/([^/]+)/notifications$').firstMatch(path);
    if (method == 'PUT' && sessionNotificationsMatch != null) {
      final sessionId = Uri.decodeComponent(sessionNotificationsMatch.group(1)!);
      if (!sessions.any((session) => session.id == sessionId)) {
        return _json({'error': 'session_not_found', 'message': 'session not found'}, 404);
      }
      final body = _decode(request.body);
      final prefs = {
        'muted': body['muted'] == true,
        'reminders_enabled': body['reminders_enabled'] != false,
      };
      sessionNotificationPrefs[sessionId] = prefs;
      return _json({
        'session': {
          'session_id': sessionId,
          'muted': prefs['muted'],
          'reminders_enabled': prefs['reminders_enabled'],
        },
      });
    }
    if (method == 'POST' && path == '/api/v1/notifications/test') {
      testNotificationCalls++;
      if (!notificationProviderConfigured) {
        return _json({
          'error': 'provider_not_configured',
          'message': 'Configure ntfy_url and ntfy_topic on the workstation',
        }, 409);
      }
      if (failTestNotification) {
        return _json({
          'error': 'notification_delivery_failed',
          'message': 'simulated delivery failure',
        }, 502);
      }
      return _json({
        'ok': true,
        'notification': {'id': 'test-1', 'kind': 'test', 'status': 'SENT'},
      });
    }
    if (method == 'GET' && path == '/api/v1/notifications') {
      return _json({'notifications': []});
    }
    if (method == 'GET' && path == '/api/v1/devices') {
      return _json({
        'devices': devices
            .map((device) => {
                  'id': device.id,
                  'name': device.name,
                  'created_at': device.createdAt.millisecondsSinceEpoch,
                  'last_seen_at': device.lastSeenAt.millisecondsSinceEpoch,
                })
            .toList(),
      });
    }
    final deviceMatch = RegExp(r'^/api/v1/devices/([^/]+)$').firstMatch(path);
    if (method == 'DELETE' && deviceMatch != null) {
      final id = Uri.decodeComponent(deviceMatch.group(1)!);
      devices.removeWhere((device) => device.id == id);
      return http.Response('', 204);
    }
    if (method == 'GET' && path == '/api/v1/audit') {
      return _json({'audit': []});
    }
    return _json({'error': 'not_found', 'message': 'not found'}, 404);
  }

  Map<String, dynamic> _notificationSettingsResponse() {
    return {
      'provider': notificationProvider,
      'provider_configured': notificationProviderConfigured,
      'enabled': notificationProviderConfigured && notificationSettings['enabled'] != false,
      'settings': notificationSettings,
      'sessions': sessionNotificationPrefs.entries
          .map((entry) => {
                'session_id': entry.key,
                'muted': entry.value['muted'] ?? false,
                'reminders_enabled': entry.value['reminders_enabled'] ?? true,
              })
          .toList(),
    };
  }

  bool _authorized(http.Request request) {
    final expected = validToken;
    if (expected == null) return false;
    String? authorization;
    request.headers.forEach((key, value) {
      if (key.toLowerCase() == 'authorization') authorization = value;
    });
    return authorization == 'Bearer $expected';
  }

  Map<String, dynamic> _decode(String body) {
    if (body.trim().isEmpty) return {};
    final decoded = jsonDecode(body);
    if (decoded is Map<String, dynamic>) return decoded;
    if (decoded is Map) {
      return decoded.map((key, value) => MapEntry(key.toString(), value));
    }
    return {};
  }

  http.Response _json(Object body, [int status = 200]) {
    return http.Response(
      jsonEncode(body),
      status,
      headers: {'content-type': 'application/json'},
    );
  }
}

ConversationItem makeUserMessage(
  String id,
  String text, {
  int? tsMs,
}) {
  return ConversationItem(
    kind: 'user_message',
    id: id,
    tsMs: tsMs ?? DateTime.now().millisecondsSinceEpoch,
    blocks: [ConversationBlock(type: 'text', text: text)],
  );
}

ConversationItem makeAssistantMessage(
  String id,
  List<ConversationBlock> blocks, {
  String? messageId,
  int? tsMs,
}) {
  return ConversationItem(
    kind: 'assistant_message',
    id: id,
    messageId: messageId ?? id.replaceFirst('assistant:', ''),
    tsMs: tsMs ?? DateTime.now().millisecondsSinceEpoch,
    blocks: blocks,
  );
}

ConversationItem makeToolResult(
  String id,
  String toolUseId,
  String content, {
  bool isError = false,
  int? tsMs,
  int imageCount = 0,
  List<MediaRef> media = const [],
}) {
  return ConversationItem(
    kind: 'tool_result',
    id: id,
    tsMs: tsMs ?? DateTime.now().millisecondsSinceEpoch,
    toolUseId: toolUseId,
    content: content,
    isError: isError,
    imageCount: imageCount,
    media: media,
  );
}

Session makeSession({
  String id = 'session-1',
  String title = 'Fix parser',
  String project = 'demo-project',
  String? cwd,
  SessionState state = SessionState.running,
  String lastPrompt = '',
  String lastAssistant = '',
  String? currentTool,
  DateTime? lastActivity,
}) {
  final now = lastActivity ?? DateTime.now();
  return Session(
    id: id,
    title: title,
    project: project,
    cwd: cwd ?? 'C:\\work\\$project',
    state: state,
    createdAt: now.subtract(const Duration(minutes: 5)),
    lastActivity: now,
    lastPrompt: lastPrompt,
    lastAssistant: lastAssistant,
    currentTool: currentTool,
    pendingInteraction: null,
  );
}

Interaction makeInteraction({
  String id = 'interaction-1',
  String sessionId = 'session-1',
  String project = 'demo-project',
  String sessionTitle = 'Fix parser',
  String kind = 'permission',
  String toolName = 'Bash',
  Map<String, dynamic>? toolInput,
  String summary = 'Bash: cargo test',
  InteractionStatus status = InteractionStatus.pending,
  Duration expiresIn = const Duration(minutes: 2),
}) {
  final now = DateTime.now();
  return Interaction(
    id: id,
    sessionId: sessionId,
    project: project,
    sessionTitle: sessionTitle,
    kind: kind,
    toolName: toolName,
    toolInput: toolInput ?? {'command': 'cargo test', 'description': 'Run tests'},
    permissionSuggestions: const [],
    summary: summary,
    createdAt: now,
    expiresAt: now.add(expiresIn),
    status: status,
    resolvedAt: null,
    resolvedBy: null,
    resolvedByName: null,
    decisionMessage: null,
  );
}
