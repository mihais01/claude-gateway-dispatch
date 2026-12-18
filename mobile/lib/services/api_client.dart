import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:http/http.dart' as http;

import '../models/models.dart';

class ApiException implements Exception {
  const ApiException(this.statusCode, this.code, this.message);

  final int? statusCode;
  final String code;
  final String message;

  bool get isNetwork => statusCode == null && (code == 'network' || code == 'timeout');
  bool get isUnauthorized => statusCode == 401;
  bool get isConflict => statusCode == 409;
  bool get isGone => statusCode == 410;

  @override
  String toString() => message;
}

class PairResult {
  const PairResult({
    required this.deviceId,
    required this.deviceName,
    required this.token,
    required this.tokenType,
  });

  final String deviceId;
  final String deviceName;
  final String token;
  final String tokenType;
}

class SubmitPromptResult {
  const SubmitPromptResult({required this.prompt, required this.deduplicated});

  final PromptRecord prompt;
  final bool deduplicated;
}

Map<String, dynamic> _mapOf(dynamic value) {
  if (value is Map<String, dynamic>) return value;
  if (value is Map) {
    return value.map((key, val) => MapEntry(key.toString(), val));
  }
  return <String, dynamic>{};
}

List<dynamic> _listOf(dynamic value) => value is List ? value : const [];

int _intOf(dynamic value) {
  if (value is int) return value;
  if (value is num) return value.toInt();
  if (value is String) return int.tryParse(value) ?? 0;
  return 0;
}

String _stringOf(dynamic value) => value?.toString() ?? '';

class ApiClient {
  ApiClient({
    required String baseUrl,
    this.token,
    http.Client? httpClient,
    Duration timeout = const Duration(seconds: 10),
  })  : baseUrl = normalizeBaseUrl(baseUrl),
        _http = httpClient ?? http.Client(),
        _timeout = timeout;

  final String baseUrl;
  String? token;
  final http.Client _http;
  final Duration _timeout;
  bool _closed = false;

  static String normalizeBaseUrl(String input) {
    var value = input.trim();
    if (value.isEmpty) {
      throw const ApiException(null, 'invalid_url', 'Workstation URL is required');
    }
    if (!value.startsWith('http://') && !value.startsWith('https://')) {
      if (value.contains('://')) {
        throw const ApiException(
          null,
          'invalid_url',
          'Workstation URL must use http:// or https://',
        );
      }
      value = 'http://$value';
    }
    final uri = Uri.tryParse(value);
    if (uri == null || uri.host.isEmpty || (uri.scheme != 'http' && uri.scheme != 'https')) {
      throw const ApiException(
        null,
        'invalid_url',
        'Enter a valid workstation URL such as http://100.x.y.z:8787',
      );
    }
    if (uri.userInfo.isNotEmpty) {
      throw const ApiException(
        null,
        'invalid_url',
        'Workstation URL must not contain credentials',
      );
    }
    final rebuilt = Uri(
      scheme: uri.scheme,
      host: uri.host,
      port: uri.hasPort ? uri.port : null,
      path: uri.path,
    );
    var normalized = rebuilt.toString();
    while (normalized.endsWith('/')) {
      normalized = normalized.substring(0, normalized.length - 1);
    }
    return normalized;
  }

  Uri _uri(String path, [Map<String, String>? query]) {
    final base = Uri.parse('$baseUrl$path');
    if (query == null || query.isEmpty) return base;
    return base.replace(queryParameters: query);
  }

  Future<dynamic> _json(
    String method,
    String path, {
    Map<String, dynamic>? body,
    Map<String, String>? query,
    bool auth = true,
    bool allowUnauthorized = false,
    Duration? timeout,
  }) async {
    if (_closed) {
      throw const ApiException(null, 'closed', 'API client is closed');
    }
    final request = http.Request(method, _uri(path, query));
    request.headers['accept'] = 'application/json';
    if (auth && token != null && token!.isNotEmpty) {
      request.headers['authorization'] = 'Bearer $token';
    }
    if (body != null) {
      request.headers['content-type'] = 'application/json';
      request.body = jsonEncode(body);
    }
    http.Response response;
    final requestTimeout = timeout ?? _timeout;
    try {
      final streamed = await _http.send(request).timeout(requestTimeout);
      response = await http.Response.fromStream(streamed).timeout(requestTimeout);
    } on TimeoutException {
      throw const ApiException(null, 'timeout', 'Request timed out');
    } on SocketException {
      throw const ApiException(null, 'network', 'Cannot reach the workstation');
    } on HttpException {
      throw const ApiException(null, 'network', 'Connection failed');
    } on http.ClientException {
      throw const ApiException(null, 'network', 'Cannot reach the workstation');
    } catch (_) {
      throw const ApiException(null, 'network', 'Cannot reach the workstation');
    }

    if (response.statusCode == 204) return null;
    dynamic decoded;
    if (response.body.trim().isNotEmpty) {
      try {
        decoded = jsonDecode(response.body);
      } catch (_) {
        decoded = null;
      }
    }
    if (response.statusCode < 200 || response.statusCode >= 300) {
      final errorMap = _mapOf(decoded);
      final code = _stringOf(errorMap['error']);
      final message = _stringOf(errorMap['message']);
      if (response.statusCode == 401 && !allowUnauthorized) {
        throw ApiException(401, code.isEmpty ? 'unauthorized' : code, message.isEmpty ? 'Device authentication required' : message);
      }
      throw ApiException(
        response.statusCode,
        code.isEmpty ? 'http_${response.statusCode}' : code,
        message.isEmpty ? 'Request failed (${response.statusCode})' : message,
      );
    }
    if (decoded == null && response.body.trim().isNotEmpty) {
      throw const ApiException(null, 'invalid_response', 'Workstation returned an unexpected response');
    }
    return decoded;
  }

  Future<HealthStatus> health() async {
    final data = await _json('GET', '/api/v1/health', auth: false, allowUnauthorized: true);
    return HealthStatus.fromJson(_mapOf(data));
  }

  Future<AuthStatus> authStatus() async {
    final data = await _json('GET', '/api/v1/auth/status', allowUnauthorized: true);
    return AuthStatus.fromJson(_mapOf(data));
  }

  Future<PairResult> pairComplete({required String code, required String deviceName}) async {
    final data = await _json(
      'POST',
      '/api/v1/pair/complete',
      auth: false,
      allowUnauthorized: true,
      body: {'code': code.trim(), 'device_name': deviceName.trim()},
    );
    final map = _mapOf(data);
    return PairResult(
      deviceId: _stringOf(map['device_id']),
      deviceName: _stringOf(map['device_name']),
      token: _stringOf(map['token']),
      tokenType: _stringOf(map['token_type']),
    );
  }

  Future<List<Session>> getSessions() async {
    final data = _mapOf(await _json('GET', '/api/v1/sessions'));
    return _listOf(data['sessions'])
        .map((item) => Session.fromJson(_mapOf(item)))
        .toList(growable: false);
  }

  Future<Session> getSession(String sessionId) async {
    final data = _mapOf(await _json('GET', '/api/v1/sessions/${Uri.encodeComponent(sessionId)}'));
    return Session.fromJson(_mapOf(data['session']));
  }

  Future<List<String>> getProjects() async {
    final data = _mapOf(await _json('GET', '/api/v1/projects'));
    return _listOf(data['projects']).whereType<String>().toList(growable: false);
  }

  Future<SessionCreationResult> createSession({
    required String project,
    required String prompt,
    required String clientRequestId,
  }) async {
    final data = _mapOf(await _json(
      'POST',
      '/api/v1/sessions',
      body: {
        'project': project,
        'prompt': prompt,
        'client_request_id': clientRequestId,
      },
      timeout: const Duration(seconds: 60),
    ));
    return SessionCreationResult.fromJson(data);
  }

  Future<void> archiveSession(String sessionId) async {
    await _json(
      'POST',
      '/api/v1/sessions/${Uri.encodeComponent(sessionId)}/archive',
      timeout: const Duration(seconds: 45),
    );
  }

  Future<ConversationPage> getConversation(
    String sessionId, {
    int limit = 50,
    String? before,
    String? after,
  }) async {
    final query = <String, String>{
      'limit': limit.clamp(1, 100).toString(),
    };
    if (before != null) query['before'] = before;
    if (after != null) query['after'] = after;
    final data = _mapOf(await _json(
      'GET',
      '/api/v1/sessions/${Uri.encodeComponent(sessionId)}/conversation',
      query: query,
    ));
    return ConversationPage.fromJson(data);
  }

  Future<http.Response> _sendRaw(
    String method,
    String path, {
    Uint8List? bodyBytes,
    Map<String, String>? headers,
    Map<String, String>? query,
    Duration? timeout,
    bool allowUnauthorized = false,
  }) async {
    if (_closed) {
      throw const ApiException(null, 'closed', 'API client is closed');
    }
    final request = http.Request(method, _uri(path, query));
    request.headers['accept'] = '*/*';
    if (token != null && token!.isNotEmpty) {
      request.headers['authorization'] = 'Bearer $token';
    }
    if (headers != null) request.headers.addAll(headers);
    if (bodyBytes != null) request.bodyBytes = bodyBytes;
    final effectiveTimeout = timeout ?? _timeout;
    http.Response response;
    try {
      final streamed = await _http.send(request).timeout(effectiveTimeout);
      response = await http.Response.fromStream(streamed).timeout(effectiveTimeout);
    } on TimeoutException {
      throw const ApiException(null, 'timeout', 'Request timed out');
    } on SocketException {
      throw const ApiException(null, 'network', 'Cannot reach the workstation');
    } on HttpException {
      throw const ApiException(null, 'network', 'Connection failed');
    } on http.ClientException {
      throw const ApiException(null, 'network', 'Cannot reach the workstation');
    } catch (_) {
      throw const ApiException(null, 'network', 'Cannot reach the workstation');
    }
    if (response.statusCode < 200 || response.statusCode >= 300) {
      Map<String, dynamic> errorMap = const {};
      try {
        errorMap = _mapOf(jsonDecode(response.body));
      } catch (_) {}
      final code = _stringOf(errorMap['error']).isEmpty
          ? 'http_${response.statusCode}'
          : _stringOf(errorMap['error']);
      final message = _stringOf(errorMap['message']).isEmpty
          ? 'Request failed (${response.statusCode})'
          : _stringOf(errorMap['message']);
      if (response.statusCode == 401 && !allowUnauthorized) {
        throw ApiException(401, code, message);
      }
      throw ApiException(response.statusCode, code, message);
    }
    return response;
  }

  Future<Uint8List> _bytes(
    String method,
    String path, {
    Uint8List? bodyBytes,
    Map<String, String>? headers,
    Map<String, String>? query,
    Duration? timeout,
    int maxBytes = 26 * 1024 * 1024,
  }) async {
    final response = await _sendRaw(
      method,
      path,
      bodyBytes: bodyBytes,
      headers: headers,
      query: query,
      timeout: timeout,
    );
    if (response.bodyBytes.length > maxBytes) {
      throw const ApiException(null, 'response_too_large', 'Response is too large');
    }
    return response.bodyBytes;
  }

  Future<AttachmentInfo> uploadAttachment(
    String sessionId, {
    required String filename,
    required String mediaType,
    required Uint8List bytes,
  }) async {
    final response = await _sendRaw(
      'POST',
      '/api/v1/sessions/${Uri.encodeComponent(sessionId)}/attachments',
      query: {'filename': filename},
      headers: {'content-type': mediaType},
      bodyBytes: bytes,
      timeout: const Duration(seconds: 60),
    );
    final data = _mapOf(jsonDecode(response.body));
    return AttachmentInfo.fromJson(_mapOf(data['attachment']));
  }

  Future<Uint8List> getAttachmentBytes(String sessionId, String attachmentId) {
    return _bytes(
      'GET',
      '/api/v1/sessions/${Uri.encodeComponent(sessionId)}/attachments/${Uri.encodeComponent(attachmentId)}',
      timeout: const Duration(seconds: 60),
    );
  }

  Future<Uint8List> getMediaBytes(String sessionId, String mediaId) {
    return _bytes(
      'GET',
      '/api/v1/sessions/${Uri.encodeComponent(sessionId)}/media/${Uri.encodeComponent(mediaId)}',
      timeout: const Duration(seconds: 60),
    );
  }

  Future<List<Interaction>> getInteractions({String status = 'all'}) async {
    final data = _mapOf(await _json('GET', '/api/v1/interactions', query: {'status': status}));
    return _listOf(data['interactions'])
        .map((item) => Interaction.fromJson(_mapOf(item)))
        .toList(growable: false);
  }

  Future<Interaction> getInteraction(String interactionId) async {
    final data = _mapOf(await _json(
      'GET',
      '/api/v1/interactions/${Uri.encodeComponent(interactionId)}',
    ));
    return Interaction.fromJson(_mapOf(data['interaction']));
  }

  Future<Interaction> respondInteraction({
    required String interactionId,
    required String sessionId,
    required String action,
    String? message,
    Map<String, String>? answers,
  }) async {
    final body = <String, dynamic>{
      'action': action,
      'session_id': sessionId,
    };
    if (message != null && message.trim().isNotEmpty) {
      body['message'] = message.trim();
    }
    if (answers != null) {
      body['answers'] = answers;
    }
    final data = _mapOf(await _json(
      'POST',
      '/api/v1/interactions/${Uri.encodeComponent(interactionId)}/respond',
      body: body,
    ));
    return Interaction.fromJson(_mapOf(data['interaction']));
  }

  Future<List<PromptRecord>> getPrompts(String sessionId) async {
    final data = _mapOf(await _json(
      'GET',
      '/api/v1/sessions/${Uri.encodeComponent(sessionId)}/prompts',
    ));
    return _listOf(data['prompts'])
        .map((item) => PromptRecord.fromJson(_mapOf(item)))
        .toList(growable: false);
  }

  Future<PromptRecord> getPrompt(String promptId) async {
    final data = _mapOf(await _json('GET', '/api/v1/prompts/${Uri.encodeComponent(promptId)}'));
    return PromptRecord.fromJson(_mapOf(data['prompt']));
  }

  Future<SubmitPromptResult> submitPrompt({
    required String sessionId,
    required String prompt,
    required String clientRequestId,
    List<String> attachmentIds = const [],
  }) async {
    final body = <String, dynamic>{
      'prompt': prompt,
      'client_request_id': clientRequestId,
    };
    if (attachmentIds.isNotEmpty) body['attachment_ids'] = attachmentIds;
    final data = _mapOf(await _json(
      'POST',
      '/api/v1/sessions/${Uri.encodeComponent(sessionId)}/prompts',
      body: body,
    ));
    return SubmitPromptResult(
      prompt: PromptRecord.fromJson(_mapOf(data['prompt'])),
      deduplicated: data['deduplicated'] == true,
    );
  }

  Future<NotificationServerState> getNotificationSettings() async {
    final data = _mapOf(await _json('GET', '/api/v1/notifications/settings'));
    return NotificationServerState.fromJson(data);
  }

  Future<NotificationServerState> updateNotificationSettings({
    bool? privacySafeContent,
    bool? includeProjectName,
    bool? quietHoursEnabled,
    int? quietHoursStartMinutes,
    int? quietHoursEndMinutes,
    int? permissionReminderMs,
  }) async {
    final body = <String, dynamic>{};
    if (privacySafeContent != null) body['privacy_safe_content'] = privacySafeContent;
    if (includeProjectName != null) body['include_project_name'] = includeProjectName;
    if (quietHoursEnabled != null) body['quiet_hours_enabled'] = quietHoursEnabled;
    if (quietHoursStartMinutes != null) {
      body['quiet_hours_start_minutes'] = quietHoursStartMinutes;
    }
    if (quietHoursEndMinutes != null) {
      body['quiet_hours_end_minutes'] = quietHoursEndMinutes;
    }
    if (permissionReminderMs != null) body['permission_reminder_ms'] = permissionReminderMs;
    final data = _mapOf(await _json('PUT', '/api/v1/notifications/settings', body: body));
    return NotificationServerState.fromJson({
      ...data,
      'sessions': data['sessions'] ?? const [],
    });
  }

  Future<SessionNotificationPrefs> updateSessionNotificationPrefs({
    required String sessionId,
    required bool muted,
    required bool remindersEnabled,
  }) async {
    final data = _mapOf(await _json(
      'PUT',
      '/api/v1/sessions/${Uri.encodeComponent(sessionId)}/notifications',
      body: {'muted': muted, 'reminders_enabled': remindersEnabled},
    ));
    return SessionNotificationPrefs.fromJson(_mapOf(data['session']));
  }

  Future<void> sendTestNotification() async {
    await _json('POST', '/api/v1/notifications/test');
  }

  Future<List<Map<String, dynamic>>> getNotifications({int limit = 50}) async {
    final data = _mapOf(await _json(
      'GET',
      '/api/v1/notifications',
      query: {'limit': limit.clamp(1, 200).toString()},
    ));
    return _listOf(data['notifications'])
        .whereType<Map>()
        .map((item) => _mapOf(item))
        .toList(growable: false);
  }

  Future<List<PublicDevice>> getDevices() async {
    final data = _mapOf(await _json('GET', '/api/v1/devices'));
    return _listOf(data['devices'])
        .map((item) => PublicDevice.fromJson(_mapOf(item)))
        .toList(growable: false);
  }

  Future<void> revokeDevice(String deviceId) async {
    await _json('DELETE', '/api/v1/devices/${Uri.encodeComponent(deviceId)}');
  }

  Future<List<AuditEntry>> getAudit({int limit = 100}) async {
    final data = _mapOf(await _json(
      'GET',
      '/api/v1/audit',
      query: {'limit': limit.clamp(1, 500).toString()},
    ));
    return _listOf(data['audit'])
        .map((item) => AuditEntry.fromJson(_mapOf(item)))
        .toList(growable: false);
  }

  void close() {
    if (!_closed) {
      _closed = true;
      _http.close();
    }
  }
}

class AuditEntry {
  const AuditEntry({
    required this.id,
    required this.action,
    required this.ts,
    required this.actorDeviceName,
    required this.sessionId,
    required this.detail,
  });

  final int id;
  final String action;
  final DateTime ts;
  final String? actorDeviceName;
  final String? sessionId;
  final Map<String, dynamic>? detail;

  factory AuditEntry.fromJson(Map<String, dynamic> json) {
    final ts = json['ts_ms'];
    final detail = json['detail'];
    return AuditEntry(
      id: _intOf(json['id']),
      action: _stringOf(json['action']),
      ts: DateTime.fromMillisecondsSinceEpoch(ts is num ? ts.toInt() : 0),
      actorDeviceName: json['actor_device_name'] as String?,
      sessionId: json['session_id'] as String?,
      detail: detail is Map
          ? detail.map((key, value) => MapEntry(key.toString(), value))
          : null,
    );
  }
}
