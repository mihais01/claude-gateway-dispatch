import 'dart:convert';

int _intOf(dynamic value, [int fallback = 0]) {
  if (value is int) return value;
  if (value is num) return value.toInt();
  if (value is String) return int.tryParse(value) ?? fallback;
  return fallback;
}

DateTime _timeOf(dynamic value) {
  final ms = _intOf(value);
  return DateTime.fromMillisecondsSinceEpoch(ms);
}

Map<String, dynamic>? _mapOf(dynamic value) {
  if (value is Map<String, dynamic>) return value;
  if (value is Map) {
    return value.map((key, val) => MapEntry(key.toString(), val));
  }
  return null;
}

List<dynamic> _listOf(dynamic value) {
  return value is List ? value : const [];
}

String _stringOf(dynamic value, [String fallback = '']) {
  if (value == null) return fallback;
  return value.toString();
}

enum SessionState {
  starting,
  idle,
  running,
  waitingForPermission,
  waitingForUserInput,
  waitingForPlanApproval,
  completed,
  failed,
  interrupted,
  disconnected,
  closed,
  unknown;

  static SessionState parse(String? value) {
    switch (value) {
      case 'STARTING':
        return SessionState.starting;
      case 'IDLE':
        return SessionState.idle;
      case 'RUNNING':
        return SessionState.running;
      case 'WAITING_FOR_PERMISSION':
        return SessionState.waitingForPermission;
      case 'WAITING_FOR_USER_INPUT':
        return SessionState.waitingForUserInput;
      case 'WAITING_FOR_PLAN_APPROVAL':
        return SessionState.waitingForPlanApproval;
      case 'COMPLETED':
        return SessionState.completed;
      case 'FAILED':
        return SessionState.failed;
      case 'INTERRUPTED':
        return SessionState.interrupted;
      case 'DISCONNECTED':
        return SessionState.disconnected;
      case 'CLOSED':
        return SessionState.closed;
      default:
        return SessionState.unknown;
    }
  }

  String get label => switch (this) {
        SessionState.starting => 'STARTING',
        SessionState.idle => 'IDLE',
        SessionState.running => 'RUNNING',
        SessionState.waitingForPermission => 'WAITING FOR PERMISSION',
        SessionState.waitingForUserInput => 'WAITING FOR INPUT',
        SessionState.waitingForPlanApproval => 'WAITING FOR PLAN',
        SessionState.completed => 'COMPLETED',
        SessionState.failed => 'FAILED',
        SessionState.interrupted => 'INTERRUPTED',
        SessionState.disconnected => 'DISCONNECTED',
        SessionState.closed => 'CLOSED',
        SessionState.unknown => 'UNKNOWN',
      };

  bool get isWaiting =>
      this == SessionState.waitingForPermission ||
      this == SessionState.waitingForUserInput ||
      this == SessionState.waitingForPlanApproval;
}

class PendingInteraction {
  const PendingInteraction({
    required this.id,
    required this.kind,
    required this.toolName,
    required this.summary,
    required this.createdAt,
    required this.expiresAt,
  });

  final String id;
  final String kind;
  final String toolName;
  final String summary;
  final DateTime createdAt;
  final DateTime expiresAt;

  factory PendingInteraction.fromJson(Map<String, dynamic> json) {
    return PendingInteraction(
      id: _stringOf(json['id']),
      kind: _stringOf(json['kind']),
      toolName: _stringOf(json['tool_name']),
      summary: _stringOf(json['summary']),
      createdAt: _timeOf(json['created_at']),
      expiresAt: _timeOf(json['expires_at']),
    );
  }
}

class Session {
  const Session({
    required this.id,
    required this.title,
    required this.project,
    required this.cwd,
    required this.state,
    required this.createdAt,
    required this.lastActivity,
    required this.lastPrompt,
    required this.lastAssistant,
    required this.currentTool,
    required this.pendingInteraction,
  });

  final String id;
  final String title;
  final String project;
  final String cwd;
  final SessionState state;
  final DateTime createdAt;
  final DateTime lastActivity;
  final String lastPrompt;
  final String lastAssistant;
  final String? currentTool;
  final PendingInteraction? pendingInteraction;

  factory Session.fromJson(Map<String, dynamic> json) {
    final pending = _mapOf(json['pending_interaction']);
    return Session(
      id: _stringOf(json['id']),
      title: _stringOf(json['title']),
      project: _stringOf(json['project']),
      cwd: _stringOf(json['cwd']),
      state: SessionState.parse(json['state'] as String?),
      createdAt: _timeOf(json['created_at']),
      lastActivity: _timeOf(json['last_activity']),
      lastPrompt: _stringOf(json['last_prompt']),
      lastAssistant: _stringOf(json['last_assistant']),
      currentTool: json['current_tool'] as String?,
      pendingInteraction:
          pending == null ? null : PendingInteraction.fromJson(pending),
    );
  }

  String get shortId => id.length >= 8 ? id.substring(0, 8) : id;

  /// Claude Desktop session name, falling back to the project or session id.
  String get displayName {
    if (title.trim().isNotEmpty) return title;
    if (project.trim().isNotEmpty) return project;
    return id;
  }
}

class SessionCreationResult {
  const SessionCreationResult({
    required this.status,
    required this.creationId,
    this.session,
    this.detail,
  });

  final String status;
  final String creationId;
  final Session? session;
  final String? detail;

  bool get isCreated => status == 'created' && session != null;
  bool get isPending => status == 'pending';

  factory SessionCreationResult.fromJson(Map<String, dynamic> json) {
    final session = _mapOf(json['session']);
    return SessionCreationResult(
      status: _stringOf(json['status']),
      creationId: _stringOf(json['creation_id']),
      session: session == null ? null : Session.fromJson(session),
      detail: json['detail'] as String?,
    );
  }
}

class EventRecord {
  const EventRecord({
    required this.seq,
    required this.tsMs,
    required this.sessionId,
    required this.kind,
    required this.summary,
    required this.detail,
  });

  final int seq;
  final int tsMs;
  final String sessionId;
  final String kind;
  final String summary;
  final Map<String, dynamic>? detail;

  DateTime get ts => DateTime.fromMillisecondsSinceEpoch(tsMs);

  factory EventRecord.fromJson(Map<String, dynamic> json) {
    return EventRecord(
      seq: _intOf(json['seq']),
      tsMs: _intOf(json['ts_ms']),
      sessionId: _stringOf(json['session_id']),
      kind: _stringOf(json['kind']),
      summary: _stringOf(json['summary']),
      detail: _mapOf(json['detail']),
    );
  }
}

class AttachmentInfo {
  const AttachmentInfo({
    required this.id,
    required this.sessionId,
    required this.filename,
    required this.mediaType,
    required this.sizeBytes,
    required this.sha256,
    required this.createdAt,
    required this.expiresAt,
  });

  final String id;
  final String sessionId;
  final String filename;
  final String mediaType;
  final int sizeBytes;
  final String sha256;
  final DateTime createdAt;
  final DateTime expiresAt;

  factory AttachmentInfo.fromJson(Map<String, dynamic> json) {
    return AttachmentInfo(
      id: _stringOf(json['id']),
      sessionId: _stringOf(json['session_id']),
      filename: _stringOf(json['filename']),
      mediaType: _stringOf(json['media_type']),
      sizeBytes: _intOf(json['size_bytes']),
      sha256: _stringOf(json['sha256']),
      createdAt: _timeOf(json['created_at']),
      expiresAt: _timeOf(json['expires_at']),
    );
  }
}

class MediaRef {
  const MediaRef({
    required this.id,
    this.mediaType,
    this.name,
    this.byteSize,
  });

  final String id;
  final String? mediaType;
  final String? name;
  final int? byteSize;

  factory MediaRef.fromJson(Map<String, dynamic> json) {
    return MediaRef(
      id: _stringOf(json['id']),
      mediaType: json['media_type'] as String?,
      name: json['name'] as String?,
      byteSize: json['byte_size'] == null ? null : _intOf(json['byte_size']),
    );
  }
}

class ConversationBlock {
  const ConversationBlock({
    required this.type,
    this.text = '',
    this.truncated = false,
    this.mediaType,
    this.mediaId,
    this.byteSize,
    this.id = '',
    this.name = '',
    this.input,
  });

  final String type;
  final String text;
  final bool truncated;
  final String? mediaType;
  final String? mediaId;
  final int? byteSize;
  final String id;
  final String name;
  final Object? input;

  factory ConversationBlock.fromJson(Map<String, dynamic> json) {
    return ConversationBlock(
      type: _stringOf(json['type']),
      text: _stringOf(json['text']),
      truncated: json['truncated'] == true,
      mediaType: json['media_type'] as String?,
      mediaId: json['media_id'] as String?,
      byteSize: json['byte_size'] == null ? null : _intOf(json['byte_size']),
      id: _stringOf(json['id']),
      name: _stringOf(json['name']),
      input: json['input'],
    );
  }
}

class ConversationItem {
  const ConversationItem({
    required this.kind,
    required this.id,
    required this.tsMs,
    this.messageId,
    this.blocks = const [],
    this.toolUseId,
    this.content = '',
    this.isError = false,
    this.truncated = false,
    this.imageCount = 0,
    this.media = const [],
  });

  final String kind;
  final String id;
  final int tsMs;
  final String? messageId;
  final List<ConversationBlock> blocks;
  final String? toolUseId;
  final String content;
  final bool isError;
  final bool truncated;
  final int imageCount;
  final List<MediaRef> media;

  bool get isUserMessage => kind == 'user_message';
  bool get isAssistantMessage => kind == 'assistant_message';
  bool get isToolResult => kind == 'tool_result';

  DateTime get timestamp => DateTime.fromMillisecondsSinceEpoch(tsMs);

  String get plainText => blocks
      .where((block) => block.type == 'text' && block.text.isNotEmpty)
      .map((block) => block.text)
      .join('\n');

  factory ConversationItem.fromJson(Map<String, dynamic> json) {
    return ConversationItem(
      kind: _stringOf(json['kind']),
      id: _stringOf(json['id']),
      tsMs: _intOf(json['ts_ms']),
      messageId: json['message_id'] as String?,
      blocks: _listOf(json['blocks'])
          .whereType<Map>()
          .map((item) => ConversationBlock.fromJson(_mapOf(item)!))
          .toList(growable: false),
      toolUseId: json['tool_use_id'] as String?,
      content: _stringOf(json['content']),
      isError: json['is_error'] == true,
      truncated: json['truncated'] == true,
      imageCount: _intOf(json['image_count']),
      media: _listOf(json['media'])
          .whereType<Map>()
          .map((item) => MediaRef.fromJson(_mapOf(item)!))
          .toList(growable: false),
    );
  }
}

class ConversationPage {
  const ConversationPage({
    required this.sessionId,
    required this.available,
    required this.items,
    required this.hasMore,
    this.beforeCursor,
    this.afterCursor,
  });

  final String sessionId;
  final bool available;
  final List<ConversationItem> items;
  final bool hasMore;
  final String? beforeCursor;
  final String? afterCursor;

  factory ConversationPage.fromJson(Map<String, dynamic> json) {
    return ConversationPage(
      sessionId: _stringOf(json['session_id']),
      available: json['available'] == true,
      items: _listOf(json['items'])
          .whereType<Map>()
          .map((item) => ConversationItem.fromJson(_mapOf(item)!))
          .toList(growable: false),
      hasMore: json['has_more'] == true,
      beforeCursor: json['before_cursor'] as String?,
      afterCursor: json['after_cursor'] as String?,
    );
  }
}

const Object _conversationUnset = Object();

class ConversationState {
  const ConversationState({
    this.items = const [],
    this.available = true,
    this.loaded = false,
    this.loading = false,
    this.loadingOlder = false,
    this.hasMore = false,
    this.beforeCursor,
    this.afterCursor,
    this.error,
  });

  final List<ConversationItem> items;
  final bool available;
  final bool loaded;
  final bool loading;
  final bool loadingOlder;
  final bool hasMore;
  final String? beforeCursor;
  final String? afterCursor;
  final String? error;

  ConversationState copyWith({
    List<ConversationItem>? items,
    bool? available,
    bool? loaded,
    bool? loading,
    bool? loadingOlder,
    bool? hasMore,
    Object? beforeCursor = _conversationUnset,
    Object? afterCursor = _conversationUnset,
    Object? error = _conversationUnset,
  }) {
    return ConversationState(
      items: items ?? this.items,
      available: available ?? this.available,
      loaded: loaded ?? this.loaded,
      loading: loading ?? this.loading,
      loadingOlder: loadingOlder ?? this.loadingOlder,
      hasMore: hasMore ?? this.hasMore,
      beforeCursor: identical(beforeCursor, _conversationUnset)
          ? this.beforeCursor
          : beforeCursor as String?,
      afterCursor: identical(afterCursor, _conversationUnset)
          ? this.afterCursor
          : afterCursor as String?,
      error: identical(error, _conversationUnset)
          ? this.error
          : error as String?,
    );
  }
}

enum InteractionStatus {
  pending,
  approved,
  rejected,
  expired,
  cancelled;

  static InteractionStatus parse(String? value) => switch (value) {
        'PENDING' => InteractionStatus.pending,
        'APPROVED' => InteractionStatus.approved,
        'REJECTED' => InteractionStatus.rejected,
        'EXPIRED' => InteractionStatus.expired,
        'CANCELLED' => InteractionStatus.cancelled,
        _ => InteractionStatus.expired,
      };

  String get label => switch (this) {
        InteractionStatus.pending => 'PENDING',
        InteractionStatus.approved => 'APPROVED',
        InteractionStatus.rejected => 'REJECTED',
        InteractionStatus.expired => 'EXPIRED',
        InteractionStatus.cancelled => 'CANCELLED',
      };
}

class QuestionOption {
  const QuestionOption({required this.label, this.description = ''});

  final String label;
  final String description;

  factory QuestionOption.fromJson(Map<String, dynamic> json) {
    return QuestionOption(
      label: _stringOf(json['label']),
      description: _stringOf(json['description']),
    );
  }
}

class QuestionData {
  const QuestionData({
    required this.question,
    required this.header,
    required this.options,
    required this.multiSelect,
  });

  final String question;
  final String header;
  final List<QuestionOption> options;
  final bool multiSelect;

  factory QuestionData.fromJson(Map<String, dynamic> json) {
    return QuestionData(
      question: _stringOf(json['question']),
      header: _stringOf(json['header']),
      options: _listOf(json['options'])
          .whereType<Map>()
          .map((item) => QuestionOption.fromJson(_mapOf(item)!))
          .toList(growable: false),
      multiSelect: json['multi_select'] == true || json['multiSelect'] == true,
    );
  }
}

final RegExp _highRiskCommand = RegExp(
  r'(\brm\s+-[a-zA-Z]*[rf][a-zA-Z]*\b)'
  r'|(\bgit\s+(reset\s+--hard|clean\s+-[a-zA-Z]*f|push\s+--force))'
  r'|(\bdel\s+/[sqf]\b)'
  r'|(\bremove-item\b.*-recurse)'
  r'|(\bformat\s+[a-z]:)'
  r'|(\bshutdown\b)'
  r'|(\breg\s+delete\b)'
  r'|(\b(taskkill|Stop-Process)\b)'
  r'|(\|\s*(sh|bash|powershell|pwsh)\b)',
  caseSensitive: false,
);

bool commandLooksHighRisk(String command) =>
    _highRiskCommand.hasMatch(command);

class Interaction {
  const Interaction({
    required this.id,
    required this.sessionId,
    required this.project,
    required this.sessionTitle,
    required this.kind,
    required this.toolName,
    required this.toolInput,
    required this.permissionSuggestions,
    required this.summary,
    required this.createdAt,
    required this.expiresAt,
    required this.status,
    required this.resolvedAt,
    required this.resolvedBy,
    required this.resolvedByName,
    required this.decisionMessage,
  });

  final String id;
  final String sessionId;
  final String project;
  final String sessionTitle;
  final String kind;
  final String toolName;
  final Map<String, dynamic> toolInput;
  final List<dynamic>? permissionSuggestions;
  final String summary;
  final DateTime createdAt;
  final DateTime expiresAt;
  final InteractionStatus status;
  final DateTime? resolvedAt;
  final String? resolvedBy;
  final String? resolvedByName;
  final String? decisionMessage;

  factory Interaction.fromJson(Map<String, dynamic> json) {
    final resolvedAt = json['resolved_at'];
    return Interaction(
      id: _stringOf(json['id']),
      sessionId: _stringOf(json['session_id']),
      project: _stringOf(json['project']),
      sessionTitle: _stringOf(json['session_title']),
      kind: _stringOf(json['kind'], 'permission'),
      toolName: _stringOf(json['tool_name']),
      toolInput: _mapOf(json['tool_input']) ?? const {},
      permissionSuggestions:
          json['permission_suggestions'] is List ? (json['permission_suggestions'] as List) : null,
      summary: _stringOf(json['summary']),
      createdAt: _timeOf(json['created_at']),
      expiresAt: _timeOf(json['expires_at']),
      status: InteractionStatus.parse(json['status'] as String?),
      resolvedAt: resolvedAt == null ? null : _timeOf(resolvedAt),
      resolvedBy: json['resolved_by'] as String?,
      resolvedByName: json['resolved_by_name'] as String?,
      decisionMessage: json['decision_message'] as String?,
    );
  }

  bool get isPending => status == InteractionStatus.pending;

  bool get isQuestion => kind == 'question';

  bool get isPlan => kind == 'plan';

  String get displaySummary {
    if (isQuestion) {
      final items = questions;
      if (items.isNotEmpty) {
        if (items.length == 1) return items.first.question;
        return '${items.length} questions · ${items.first.question}';
      }
    }
    if (isPlan) {
      final lines = planText.split('\n');
      for (final line in lines) {
        final cleaned = line.replaceFirst(RegExp(r'^#+\s*'), '').trim();
        if (cleaned.isNotEmpty) return cleaned;
      }
      return 'Plan ready for review';
    }
    return summary;
  }

  String get planText {
    final value = toolInput['plan'];
    if (value is String && value.trim().isNotEmpty) return value.trim();
    return summary;
  }

  String get planFilePath {
    for (final key in const ['planFilePath', 'plan_file_path', 'path']) {
      final value = toolInput[key];
      if (value is String && value.trim().isNotEmpty) return value.trim();
    }
    return '';
  }

  String? get command {
    final value = toolInput['command'];
    return value is String ? value : null;
  }

  String get operationText {
    final cmd = command;
    if (cmd != null) return cmd;
    return const JsonEncoder.withIndent('  ').convert(toolInput);
  }

  bool get isHighRisk {
    final cmd = command;
    if (cmd != null) return commandLooksHighRisk(cmd);
    return false;
  }

  List<QuestionData> get questions {
    final raw = _listOf(toolInput['questions']);
    return raw
        .whereType<Map>()
        .map((item) => QuestionData.fromJson(_mapOf(item)!))
        .toList(growable: false);
  }

  String get shortId => id.length >= 8 ? id.substring(0, 8) : id;
}

enum PromptStatus {
  queued,
  sending,
  submitted,
  confirmed,
  failed,
  deliveryUncertain;

  static PromptStatus parse(String? value) => switch (value) {
        'QUEUED' => PromptStatus.queued,
        'SENDING' => PromptStatus.sending,
        'SUBMITTED' => PromptStatus.submitted,
        'CONFIRMED' => PromptStatus.confirmed,
        'FAILED' => PromptStatus.failed,
        _ => PromptStatus.deliveryUncertain,
      };

  String get label => switch (this) {
        PromptStatus.queued => 'QUEUED',
        PromptStatus.sending => 'SENDING',
        PromptStatus.submitted => 'SUBMITTED',
        PromptStatus.confirmed => 'CONFIRMED',
        PromptStatus.failed => 'FAILED',
        PromptStatus.deliveryUncertain => 'DELIVERY UNCERTAIN',
      };

  bool get isActive =>
      this == PromptStatus.queued ||
      this == PromptStatus.sending ||
      this == PromptStatus.submitted;
}

class PromptRecord {
  const PromptRecord({
    required this.id,
    required this.sessionId,
    required this.clientRequestId,
    required this.prompt,
    required this.status,
    required this.createdAt,
    required this.updatedAt,
    required this.submittedAt,
    required this.confirmedAt,
    required this.claudePromptId,
    required this.error,
    required this.detail,
    this.attachments = const [],
  });

  final String id;
  final String sessionId;
  final String? clientRequestId;
  final String prompt;
  final PromptStatus status;
  final DateTime createdAt;
  final DateTime updatedAt;
  final DateTime? submittedAt;
  final DateTime? confirmedAt;
  final String? claudePromptId;
  final String? error;
  final String? detail;
  final List<AttachmentInfo> attachments;

  factory PromptRecord.fromJson(Map<String, dynamic> json) {
    final submittedAt = json['submitted_at'];
    final confirmedAt = json['confirmed_at'];
    return PromptRecord(
      id: _stringOf(json['id']),
      sessionId: _stringOf(json['session_id']),
      clientRequestId: json['client_request_id'] as String?,
      prompt: _stringOf(json['prompt']),
      status: PromptStatus.parse(json['status'] as String?),
      createdAt: _timeOf(json['created_at']),
      updatedAt: _timeOf(json['updated_at']),
      submittedAt: submittedAt == null ? null : _timeOf(submittedAt),
      confirmedAt: confirmedAt == null ? null : _timeOf(confirmedAt),
      claudePromptId: json['claude_prompt_id'] as String?,
      error: json['error'] as String?,
      detail: json['detail'] as String?,
      attachments: _listOf(json['attachments'])
          .whereType<Map>()
          .map((item) => AttachmentInfo.fromJson(_mapOf(item)!))
          .toList(growable: false),
    );
  }
}

class PublicDevice {
  const PublicDevice({
    required this.id,
    required this.name,
    required this.createdAt,
    required this.lastSeenAt,
  });

  final String id;
  final String name;
  final DateTime createdAt;
  final DateTime lastSeenAt;

  factory PublicDevice.fromJson(Map<String, dynamic> json) {
    return PublicDevice(
      id: _stringOf(json['id']),
      name: _stringOf(json['name']),
      createdAt: _timeOf(json['created_at']),
      lastSeenAt: _timeOf(json['last_seen_at']),
    );
  }
}

class AuthStatus {
  const AuthStatus({
    required this.authenticated,
    required this.local,
    required this.deviceId,
    required this.deviceName,
  });

  final bool authenticated;
  final bool local;
  final String deviceId;
  final String deviceName;

  factory AuthStatus.fromJson(Map<String, dynamic> json) {
    return AuthStatus(
      authenticated: json['authenticated'] == true,
      local: json['local'] == true,
      deviceId: _stringOf(json['device_id']),
      deviceName: _stringOf(json['device_name']),
    );
  }
}

class HealthStatus {
  const HealthStatus({
    required this.status,
    required this.database,
    required this.version,
    required this.api,
    required this.uptimeMs,
  });

  final String status;
  final String database;
  final String version;
  final String api;
  final int uptimeMs;

  factory HealthStatus.fromJson(Map<String, dynamic> json) {
    return HealthStatus(
      status: _stringOf(json['status'], 'unknown'),
      database: _stringOf(json['database'], 'unknown'),
      version: _stringOf(json['version']),
      api: _stringOf(json['api']),
      uptimeMs: _intOf(json['uptime_ms']),
    );
  }

  bool get isOk => status == 'ok';
}

class Snapshot {
  const Snapshot({
    required this.sessions,
    required this.events,
    required this.interactions,
    required this.cursor,
    required this.auth,
  });

  final List<Session> sessions;
  final List<EventRecord> events;
  final List<Interaction> interactions;
  final int cursor;
  final AuthStatus? auth;

  factory Snapshot.fromJson(Map<String, dynamic> json) {
    final authMap = _mapOf(json['auth']);
    return Snapshot(
      sessions: _listOf(json['sessions'])
          .whereType<Map>()
          .map((item) => Session.fromJson(_mapOf(item)!))
          .toList(growable: false),
      events: _listOf(json['events'])
          .whereType<Map>()
          .map((item) => EventRecord.fromJson(_mapOf(item)!))
          .toList(growable: false),
      interactions: _listOf(json['interactions'])
          .whereType<Map>()
          .map((item) => Interaction.fromJson(_mapOf(item)!))
          .toList(growable: false),
      cursor: _intOf(json['cursor']),
      auth: authMap == null ? null : AuthStatus.fromJson(authMap),
    );
  }
}

class Workstation {
  const Workstation({
    required this.id,
    required this.baseUrl,
    required this.deviceId,
    required this.deviceName,
    required this.pairedAt,
  });

  final String id;
  final String baseUrl;
  final String deviceId;
  final String deviceName;
  final DateTime pairedAt;

  String get displayName {
    final uri = Uri.tryParse(baseUrl);
    if (uri == null || uri.host.isEmpty) return baseUrl;
    return uri.hasPort ? '${uri.host}:${uri.port}' : uri.host;
  }

  Map<String, dynamic> toJson() => {
        'id': id,
        'base_url': baseUrl,
        'device_id': deviceId,
        'device_name': deviceName,
        'paired_at': pairedAt.millisecondsSinceEpoch,
      };

  factory Workstation.fromJson(Map<String, dynamic> json) {
    return Workstation(
      id: _stringOf(json['id']),
      baseUrl: _stringOf(json['base_url']),
      deviceId: _stringOf(json['device_id']),
      deviceName: _stringOf(json['device_name']),
      pairedAt: _timeOf(json['paired_at']),
    );
  }
}

class NotificationPreferences {
  const NotificationPreferences({
    this.privacySafeContent = true,
    this.includeProjectName = false,
    this.quietHoursEnabled = false,
    this.quietHoursStartMinutes = 22 * 60,
    this.quietHoursEndMinutes = 7 * 60,
  });

  final bool privacySafeContent;
  final bool includeProjectName;
  final bool quietHoursEnabled;
  final int quietHoursStartMinutes;
  final int quietHoursEndMinutes;

  NotificationPreferences copyWith({
    bool? privacySafeContent,
    bool? includeProjectName,
    bool? quietHoursEnabled,
    int? quietHoursStartMinutes,
    int? quietHoursEndMinutes,
  }) {
    return NotificationPreferences(
      privacySafeContent: privacySafeContent ?? this.privacySafeContent,
      includeProjectName: includeProjectName ?? this.includeProjectName,
      quietHoursEnabled: quietHoursEnabled ?? this.quietHoursEnabled,
      quietHoursStartMinutes:
          quietHoursStartMinutes ?? this.quietHoursStartMinutes,
      quietHoursEndMinutes: quietHoursEndMinutes ?? this.quietHoursEndMinutes,
    );
  }
}

class ServerNotificationSettings {
  const ServerNotificationSettings({
    required this.enabled,
    required this.privacySafeContent,
    required this.includeProjectName,
    required this.quietHoursEnabled,
    required this.quietHoursStartMinutes,
    required this.quietHoursEndMinutes,
    required this.quietHoursBypassUrgent,
    required this.permissionReminderMs,
  });

  final bool enabled;
  final bool privacySafeContent;
  final bool includeProjectName;
  final bool quietHoursEnabled;
  final int quietHoursStartMinutes;
  final int quietHoursEndMinutes;
  final bool quietHoursBypassUrgent;
  final int permissionReminderMs;

  factory ServerNotificationSettings.fromJson(Map<String, dynamic> json) {
    return ServerNotificationSettings(
      enabled: json['enabled'] != false,
      privacySafeContent: json['privacy_safe_content'] != false,
      includeProjectName: json['include_project_name'] == true,
      quietHoursEnabled: json['quiet_hours_enabled'] == true,
      quietHoursStartMinutes: _intOf(json['quiet_hours_start_minutes'], 22 * 60),
      quietHoursEndMinutes: _intOf(json['quiet_hours_end_minutes'], 7 * 60),
      quietHoursBypassUrgent: json['quiet_hours_bypass_urgent'] != false,
      permissionReminderMs: _intOf(json['permission_reminder_ms'], 60000),
    );
  }
}

class SessionNotificationPrefs {
  const SessionNotificationPrefs({
    required this.sessionId,
    required this.muted,
    required this.remindersEnabled,
  });

  final String sessionId;
  final bool muted;
  final bool remindersEnabled;

  factory SessionNotificationPrefs.fromJson(Map<String, dynamic> json) {
    return SessionNotificationPrefs(
      sessionId: _stringOf(json['session_id']),
      muted: json['muted'] == true,
      remindersEnabled: json['reminders_enabled'] != false,
    );
  }

  factory SessionNotificationPrefs.defaults(String sessionId) {
    return SessionNotificationPrefs(
      sessionId: sessionId,
      muted: false,
      remindersEnabled: true,
    );
  }
}

class NotificationServerState {
  const NotificationServerState({
    required this.provider,
    required this.providerConfigured,
    required this.enabled,
    required this.settings,
    required this.sessions,
  });

  final String provider;
  final bool providerConfigured;
  final bool enabled;
  final ServerNotificationSettings settings;
  final Map<String, SessionNotificationPrefs> sessions;

  factory NotificationServerState.fromJson(Map<String, dynamic> json) {
    final settingsMap = _mapOf(json['settings']) ?? const <String, dynamic>{};
    final sessions = <String, SessionNotificationPrefs>{};
    for (final item in _listOf(json['sessions'])) {
      if (item is Map) {
        final map = item.map((key, value) => MapEntry(key.toString(), value));
        final prefs = SessionNotificationPrefs.fromJson(map);
        if (prefs.sessionId.isNotEmpty) sessions[prefs.sessionId] = prefs;
      }
    }
    return NotificationServerState(
      provider: _stringOf(json['provider'], 'none'),
      providerConfigured: json['provider_configured'] == true,
      enabled: json['enabled'] == true,
      settings: ServerNotificationSettings.fromJson(settingsMap),
      sessions: sessions,
    );
  }
}
