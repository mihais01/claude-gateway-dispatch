import 'dart:async';
import 'dart:convert';
import 'dart:math';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart' show ThemeMode;
import 'package:http/http.dart' as http;

import '../models/models.dart';
import '../services/api_client.dart';
import '../services/realtime_client.dart';
import '../services/storage.dart';

enum AppPhase { loading, needsPairing, ready, unauthorized }

enum ConnectionPhase { disconnected, connecting, connected, reconnecting }

class AppController extends ChangeNotifier {
  AppController({
    required CredentialStore credentials,
    required PreferencesStore preferences,
    required RealtimeClient Function() realtimeFactory,
    http.Client Function()? httpClientFactory,
    List<Duration>? reconnectDelays,
    Duration heartbeatInterval = const Duration(seconds: 20),
    Duration staleConnectionTimeout = const Duration(seconds: 50),
    DateTime Function()? clock,
  })  : _credentials = credentials,
        _preferences = preferences,
        _realtimeFactory = realtimeFactory,
        _httpClientFactory = httpClientFactory ?? http.Client.new,
        reconnectDelays = reconnectDelays ?? const [
          Duration(seconds: 1),
          Duration(seconds: 2),
          Duration(seconds: 4),
          Duration(seconds: 8),
          Duration(seconds: 15),
        ],
        _heartbeatInterval = heartbeatInterval,
        _staleConnectionTimeout = staleConnectionTimeout,
        _clock = clock ?? DateTime.now {
    _realtime = _realtimeFactory();
    _messageSub = _realtime.messages.listen(_onRealtimeMessage);
    _stateSub = _realtime.states.listen(_onRealtimeState);
  }

  static const _workstationsKey = 'crc_workstations_v1';
  static const _activeKey = 'crc_active_workstation_v1';
  static const _themeKey = 'crc_theme_mode_v1';
  static const _groupActivityKey = 'crc_group_activity_v1';
  static const _notificationPreferenceStorageId = 'crc_notification_prefs_v1';

  final CredentialStore _credentials;
  final PreferencesStore _preferences;
  final RealtimeClient Function() _realtimeFactory;
  final http.Client Function() _httpClientFactory;
  final List<Duration> reconnectDelays;
  final Duration _heartbeatInterval;
  final Duration _staleConnectionTimeout;
  final DateTime Function() _clock;

  late final RealtimeClient _realtime;
  StreamSubscription<RealtimeMessage>? _messageSub;
  StreamSubscription<RealtimeConnectionState>? _stateSub;

  AppPhase _phase = AppPhase.loading;
  ConnectionPhase _connectionPhase = ConnectionPhase.disconnected;
  String? _authMessage;
  String? _backgroundError;

  List<Workstation> _workstations = [];
  Workstation? _activeWorkstation;
  ApiClient? _activeApi;
  String? _activeToken;

  List<Session> _sessions = [];
  List<Interaction> _interactions = [];
  List<EventRecord> _events = [];
  final Set<int> _eventSeqs = {};
  final Map<String, List<PromptRecord>> _promptsBySession = {};
  final Map<String, ConversationState> _conversations = {};
  final Map<String, int> _conversationRequests = {};
  final Set<String> _conversationDeltaInFlight = {};
  final Map<String, Future<Uint8List>> _mediaCache = {};
  int _workstationEpoch = 0;
  final Map<String, String> _drafts = {};
  NotificationServerState? _notificationServerState;
  final Map<String, SessionNotificationPrefs> _sessionNotificationPrefs = {};
  bool _sendingTestNotification = false;
  String? _notificationSyncError;
  HealthStatus? _health;
  AuthStatus? _auth;
  int _cursor = 0;

  final Set<String> _respondingIds = {};
  final Set<String> _sendingSessions = {};
  ThemeMode _themeMode = ThemeMode.system;
  bool _groupActivity = true;
  NotificationPreferences _notificationPreferences =
      const NotificationPreferences();

  Timer? _reconnectTimer;
  Timer? _heartbeatTimer;
  Timer? _refreshTimer;
  final Set<String> _deferredPromptSessions = {};
  bool _deferredNeedsSessions = false;
  bool _deferredNeedsInteractions = false;
  int _reconnectAttempts = 0;
  DateTime _lastMessageAt = DateTime.fromMillisecondsSinceEpoch(0);
  bool _disposed = false;

  AppPhase get phase => _phase;
  ConnectionPhase get connectionPhase => _connectionPhase;
  String? get authMessage => _authMessage;
  String? get backgroundError => _backgroundError;
  List<Workstation> get workstations => List.unmodifiable(_workstations);
  Workstation? get activeWorkstation => _activeWorkstation;
  List<Session> get sessions => List.unmodifiable(_sessions);
  List<Interaction> get pendingInteractions => List.unmodifiable(_interactions);
  List<EventRecord> get events => List.unmodifiable(_events);
  HealthStatus? get health => _health;
  AuthStatus? get auth => _auth;
  int get cursor => _cursor;
  ThemeMode get themeMode => _themeMode;
  bool get groupConversationActivity => _groupActivity;
  NotificationPreferences get notificationPreferences => _notificationPreferences;
  NotificationServerState? get notificationServerState => _notificationServerState;
  Map<String, SessionNotificationPrefs> get sessionNotificationPrefsMap =>
      Map.unmodifiable(_sessionNotificationPrefs);
  bool get sendingTestNotification => _sendingTestNotification;
  String? get notificationSyncError => _notificationSyncError;

  SessionNotificationPrefs sessionNotificationPrefsFor(String sessionId) =>
      _sessionNotificationPrefs[sessionId] ??
      SessionNotificationPrefs.defaults(sessionId);
  bool get isPairing => _pairingInProgress;
  bool _pairingInProgress = false;

  Set<String> get respondingIds => Set.unmodifiable(_respondingIds);
  Set<String> get sendingSessions => Set.unmodifiable(_sendingSessions);
  bool get isReady => _phase == AppPhase.ready;

  List<PromptRecord> promptsFor(String sessionId) =>
      List.unmodifiable(_promptsBySession[sessionId] ?? const <PromptRecord>[]);

  ConversationState conversationFor(String sessionId) =>
      _conversations[sessionId] ?? const ConversationState();

  void _resetConversations() {
    _workstationEpoch++;
    _conversations.clear();
    _conversationRequests.clear();
    _conversationDeltaInFlight.clear();
    _mediaCache.clear();
  }

  List<Interaction> interactionsForSession(String sessionId) => _interactions
      .where((interaction) => interaction.sessionId == sessionId)
      .toList(growable: false);

  Interaction? interactionById(String id) {
    for (final interaction in _interactions) {
      if (interaction.id == id) return interaction;
    }
    return null;
  }

  Session? sessionById(String id) {
    for (final session in _sessions) {
      if (session.id == id) return session;
    }
    return null;
  }

  String sessionNameForInteraction(Interaction interaction) {
    final session = sessionById(interaction.sessionId);
    if (session != null && session.title.trim().isNotEmpty) return session.title;
    if (interaction.sessionTitle.trim().isNotEmpty) return interaction.sessionTitle;
    if (interaction.project.trim().isNotEmpty) return interaction.project;
    return session?.displayName ?? interaction.sessionId;
  }

  List<EventRecord> eventsForSession(String sessionId) => _events
      .where((event) => event.sessionId == sessionId)
      .toList(growable: false);

  String draftFor(String sessionId) => _drafts[sessionId] ?? '';

  static String _draftKey(String sessionId) {
    final encoded = base64Url.encode(utf8.encode(sessionId)).replaceAll('=', '');
    return 'crc_draft_$encoded';
  }

  String _newRequestId() {
    final random = Random.secure();
    final bytes = List<int>.generate(16, (_) => random.nextInt(256));
    return bytes.map((byte) => byte.toRadixString(16).padLeft(2, '0')).join();
  }

  void _notify() {
    if (!_disposed) notifyListeners();
  }

  // ---------------------------------------------------------------------------
  // Lifecycle and persistence
  // ---------------------------------------------------------------------------

  Future<void> init() async {
    await _loadPreferences();
    await _loadWorkstations();
    _notify();
    final active = _activeWorkstation;
    if (active != null) {
      final token = await _credentials.readToken(active.id);
      if (token != null && token.isNotEmpty) {
        _activateWorkstation(active, token);
        await _afterActivated();
        return;
      }
    }
    _phase = AppPhase.needsPairing;
    _notify();
  }

  Future<void> _loadPreferences() async {
    final theme = await _preferences.getString(_themeKey);
    _themeMode = switch (theme) {
      'light' => ThemeMode.light,
      'dark' => ThemeMode.dark,
      _ => ThemeMode.system,
    };
    final groupActivity = await _preferences.getString(_groupActivityKey);
    _groupActivity = groupActivity != '0';
    final notificationJson = await _preferences.getString(_notificationPreferenceStorageId);
    if (notificationJson != null && notificationJson.isNotEmpty) {
      try {
        final map = jsonDecode(notificationJson);
        if (map is Map) {
          _notificationPreferences = NotificationPreferences(
            privacySafeContent: map['privacy_safe_content'] != false,
            includeProjectName: map['include_project_name'] == true,
            quietHoursEnabled: map['quiet_hours_enabled'] == true,
            quietHoursStartMinutes: (map['quiet_hours_start'] as num?)?.toInt() ?? 22 * 60,
            quietHoursEndMinutes: (map['quiet_hours_end'] as num?)?.toInt() ?? 7 * 60,
          );
        }
      } catch (_) {
        // Ignore corrupt preferences and keep defaults.
      }
    }
  }

  Future<void> _loadWorkstations() async {
    final raw = await _preferences.getString(_workstationsKey);
    final loaded = <Workstation>[];
    if (raw != null && raw.isNotEmpty) {
      try {
        final decoded = jsonDecode(raw);
        if (decoded is List) {
          for (final item in decoded) {
            if (item is Map) {
              final map = item.map((key, value) => MapEntry(key.toString(), value));
              final workstation = Workstation.fromJson(map);
              if (workstation.id.isNotEmpty && workstation.baseUrl.isNotEmpty) {
                loaded.add(workstation);
              }
            }
          }
        }
      } catch (_) {
        // Ignore corrupt workstation list.
      }
    }
    _workstations = loaded;
    final activeId = await _preferences.getString(_activeKey);
    _activeWorkstation = _findWorkstation(activeId);
  }

  Workstation? _findWorkstation(String? id) {
    if (id == null) return null;
    for (final workstation in _workstations) {
      if (workstation.id == id) return workstation;
    }
    return null;
  }

  Future<void> _saveWorkstations() async {
    await _preferences.setString(
      _workstationsKey,
      jsonEncode(_workstations.map((workstation) => workstation.toJson()).toList()),
    );
    final activeId = _activeWorkstation?.id;
    if (activeId == null) {
      await _preferences.remove(_activeKey);
    } else {
      await _preferences.setString(_activeKey, activeId);
    }
  }

  void _activateWorkstation(Workstation workstation, String token) {
    _stopRealtime();
    _resetConversations();
    _activeApi?.close();
    _activeWorkstation = workstation;
    _activeToken = token;
    _activeApi = ApiClient(
      baseUrl: workstation.baseUrl,
      token: token,
      httpClient: _httpClientFactory(),
    );
    _sessions = [];
    _interactions = [];
    _events = [];
    _eventSeqs.clear();
    _promptsBySession.clear();
    _health = null;
    _auth = null;
    _cursor = 0;
    _backgroundError = null;
    _authMessage = null;
    _notificationServerState = null;
    _sessionNotificationPrefs.clear();
    _notificationSyncError = null;
    _connectionPhase = ConnectionPhase.disconnected;
    _phase = AppPhase.ready;
  }

  void _deactivate() {
    _stopRealtime();
    _resetConversations();
    _activeApi?.close();
    _activeApi = null;
    _activeToken = null;
    _activeWorkstation = null;
    _sessions = [];
    _interactions = [];
    _events = [];
    _eventSeqs.clear();
    _promptsBySession.clear();
    _health = null;
    _auth = null;
    _cursor = 0;
    _notificationServerState = null;
    _sessionNotificationPrefs.clear();
    _notificationSyncError = null;
    _connectionPhase = ConnectionPhase.disconnected;
    _phase = AppPhase.needsPairing;
    _notify();
  }

  Future<void> _afterActivated() async {
    await refreshAll();
    if (_phase != AppPhase.ready || _disposed) return;
    _startRealtime();
  }

  Future<void> pair({
    required String baseUrl,
    required String code,
    required String deviceName,
  }) async {
    final normalized = ApiClient.normalizeBaseUrl(baseUrl);
    final trimmedCode = code.trim();
    if (trimmedCode.isEmpty) {
      throw const ApiException(null, 'invalid_code', 'Enter the pairing code shown on the workstation');
    }
    var trimmedDevice = deviceName.trim();
    if (trimmedDevice.isEmpty) trimmedDevice = 'Android phone';
    if (trimmedDevice.length > 64) {
      throw const ApiException(null, 'invalid_device_name', 'Device name must be at most 64 characters');
    }
    if (_pairingInProgress) {
      throw const ApiException(null, 'busy', 'Pairing is already in progress');
    }
    _pairingInProgress = true;
    _notify();
    final pairingClient = ApiClient(
      baseUrl: normalized,
      httpClient: _httpClientFactory(),
    );
    try {
      final result = await pairingClient.pairComplete(
        code: trimmedCode,
        deviceName: trimmedDevice,
      );
      if (result.token.isEmpty || result.deviceId.isEmpty) {
        throw const ApiException(null, 'invalid_response', 'Workstation did not return device credentials');
      }
      final workstation = Workstation(
        id: normalized,
        baseUrl: normalized,
        deviceId: result.deviceId,
        deviceName: result.deviceName.isEmpty ? trimmedDevice : result.deviceName,
        pairedAt: _clock(),
      );
      await _credentials.writeToken(workstation.id, result.token);
      final existing = _workstations.indexWhere((item) => item.id == workstation.id);
      if (existing >= 0) {
        _workstations[existing] = workstation;
      } else {
        _workstations.add(workstation);
      }
      _activateWorkstation(workstation, result.token);
      await _saveWorkstations();
      _notify();
      await _afterActivated();
    } finally {
      pairingClient.close();
      _pairingInProgress = false;
      _notify();
    }
  }

  Future<void> switchWorkstation(String workstationId) async {
    final workstation = _findWorkstation(workstationId);
    if (workstation == null) {
      throw const ApiException(null, 'not_found', 'Workstation not found');
    }
    final token = await _credentials.readToken(workstation.id);
    if (token == null || token.isEmpty) {
      throw const ApiException(null, 'unauthorized', 'Pairing credentials are missing; pair again');
    }
    await _preferences.setString(_activeKey, workstation.id);
    _activateWorkstation(workstation, token);
    _notify();
    await _afterActivated();
  }

  Future<void> removeWorkstation(String workstationId) async {
    final workstation = _findWorkstation(workstationId);
    if (workstation == null) return;
    final token = await _credentials.readToken(workstation.id);
    if (token != null && token.isNotEmpty) {
      final api = ApiClient(
        baseUrl: workstation.baseUrl,
        token: token,
        httpClient: _httpClientFactory(),
      );
      try {
        await api.revokeDevice(workstation.deviceId);
      } on ApiException catch (error) {
        // Already revoked or unknown on server is fine; network errors must not
        // silently leave an authorized token behind.
        if (!(error.isUnauthorized || error.statusCode == 404 || error.isGone)) {
          rethrow;
        }
      } finally {
        api.close();
      }
    }
    await _credentials.deleteToken(workstation.id);
    _workstations.removeWhere((item) => item.id == workstationId);
    final wasActive = _activeWorkstation?.id == workstationId;
    if (wasActive) {
      _activeWorkstation = null;
      _stopRealtime();
      _activeApi?.close();
      _activeApi = null;
      _activeToken = null;
    }
    await _saveWorkstations();
    if (wasActive) {
      if (_workstations.isNotEmpty) {
        await switchWorkstation(_workstations.first.id);
      } else {
        _deactivate();
      }
    } else {
      _notify();
    }
  }

  Future<void> unpairActiveDevice() async {
    final active = _activeWorkstation;
    if (active == null) return;
    await removeWorkstation(active.id);
  }

  Future<void> revokeDevice(String deviceId) async {
    final api = _activeApi;
    if (api == null) return;
    await api.revokeDevice(deviceId);
    if (deviceId == _activeWorkstation?.deviceId) {
      await _forgetActiveDeviceLocally();
      return;
    }
    _notify();
  }

  Future<void> _forgetActiveDeviceLocally() async {
    final active = _activeWorkstation;
    if (active == null) return;
    await _credentials.deleteToken(active.id);
    _workstations.removeWhere((item) => item.id == active.id);
    await _saveWorkstations();
    _activeWorkstation = null;
    _stopRealtime();
    _activeApi?.close();
    _activeApi = null;
    _activeToken = null;
    if (_workstations.isNotEmpty) {
      await switchWorkstation(_workstations.first.id);
    } else {
      _deactivate();
    }
  }

  Future<List<PublicDevice>> fetchDevices() async {
    final api = _activeApi;
    if (api == null) return const [];
    try {
      return await api.getDevices();
    } on ApiException catch (error) {
      if (error.isUnauthorized) _handleUnauthorized();
      rethrow;
    }
  }

  Future<List<AuditEntry>> fetchAudit({int limit = 50}) async {
    final api = _activeApi;
    if (api == null) return const [];
    try {
      return await api.getAudit(limit: limit);
    } on ApiException catch (error) {
      if (error.isUnauthorized) _handleUnauthorized();
      rethrow;
    }
  }

  // ---------------------------------------------------------------------------
  // Theme, notifications, drafts
  // ---------------------------------------------------------------------------

  Future<void> setThemeMode(ThemeMode mode) async {
    _themeMode = mode;
    _notify();
    await _preferences.setString(
      _themeKey,
      switch (mode) {
        ThemeMode.light => 'light',
        ThemeMode.dark => 'dark',
        ThemeMode.system => 'system',
      },
    );
  }

  Future<void> setGroupConversationActivity(bool value) async {
    _groupActivity = value;
    _notify();
    await _preferences.setString(_groupActivityKey, value ? '1' : '0');
  }

  Future<void> setNotificationPreferences(NotificationPreferences preferences) async {
    _notificationPreferences = preferences;
    _notify();
    await _preferences.setString(
      _notificationPreferenceStorageId,
      jsonEncode({
        'privacy_safe_content': preferences.privacySafeContent,
        'include_project_name': preferences.includeProjectName,
        'quiet_hours_enabled': preferences.quietHoursEnabled,
        'quiet_hours_start': preferences.quietHoursStartMinutes,
        'quiet_hours_end': preferences.quietHoursEndMinutes,
      }),
    );
    final api = _activeApi;
    if (api != null) {
      try {
        _notificationServerState = await api.updateNotificationSettings(
          privacySafeContent: preferences.privacySafeContent,
          includeProjectName: preferences.includeProjectName,
          quietHoursEnabled: preferences.quietHoursEnabled,
          quietHoursStartMinutes: preferences.quietHoursStartMinutes,
          quietHoursEndMinutes: preferences.quietHoursEndMinutes,
        );
        _sessionNotificationPrefs
          ..clear()
          ..addAll(_notificationServerState!.sessions);
        _notificationSyncError = null;
      } on ApiException catch (error) {
        if (error.isUnauthorized) {
          _handleUnauthorized();
        } else {
          _notificationSyncError = error.message;
        }
      }
      _notify();
    }
  }

  Future<void> refreshNotificationSettings() async {
    await _refreshNotificationState();
  }

  Future<void> _refreshNotificationState() async {
    final api = _activeApi;
    if (api == null) return;
    try {
      final state = await api.getNotificationSettings();
      _notificationServerState = state;
      _sessionNotificationPrefs
        ..clear()
        ..addAll(state.sessions);
      _notificationSyncError = null;
      _notify();
    } on ApiException catch (error) {
      if (error.isUnauthorized) {
        _handleUnauthorized();
      } else {
        _notificationSyncError = error.message;
        _notify();
      }
    } catch (_) {
      _notificationSyncError = 'Could not load notification settings from the workstation.';
      _notify();
    }
  }

  Future<SessionNotificationPrefs> updateSessionNotificationPrefs(
    String sessionId, {
    required bool muted,
    required bool remindersEnabled,
  }) async {
    final api = _activeApi;
    if (api == null) {
      throw const ApiException(null, 'unauthorized', 'Not connected to a workstation');
    }
    try {
      final prefs = await api.updateSessionNotificationPrefs(
        sessionId: sessionId,
        muted: muted,
        remindersEnabled: remindersEnabled,
      );
      _sessionNotificationPrefs[sessionId] = prefs;
      final current = _notificationServerState;
      if (current != null) {
        _notificationServerState = NotificationServerState(
          provider: current.provider,
          providerConfigured: current.providerConfigured,
          enabled: current.enabled,
          settings: current.settings,
          sessions: Map.unmodifiable(_sessionNotificationPrefs),
        );
      }
      _notify();
      return prefs;
    } on ApiException catch (error) {
      if (error.isUnauthorized) _handleUnauthorized();
      rethrow;
    }
  }

  Future<void> sendTestNotification() async {
    final api = _activeApi;
    if (api == null) {
      throw const ApiException(null, 'unauthorized', 'Not connected to a workstation');
    }
    if (_sendingTestNotification) return;
    _sendingTestNotification = true;
    _notify();
    try {
      await api.sendTestNotification();
      _notificationSyncError = null;
    } on ApiException catch (error) {
      if (error.isUnauthorized) _handleUnauthorized();
      rethrow;
    } finally {
      _sendingTestNotification = false;
      _notify();
    }
  }

  Future<void> loadDraft(String sessionId) async {
    if (_drafts.containsKey(sessionId)) return;
    final stored = await _preferences.getString(_draftKey(sessionId));
    _drafts.putIfAbsent(sessionId, () => stored ?? '');
  }

  void updateDraft(String sessionId, String text) {
    _drafts[sessionId] = text;
    unawaited(_preferences.setString(_draftKey(sessionId), text));
  }

  Future<void> clearDraft(String sessionId) async {
    _drafts[sessionId] = '';
    await _preferences.remove(_draftKey(sessionId));
  }

  // ---------------------------------------------------------------------------
  // API refresh
  // ---------------------------------------------------------------------------

  Future<void> refreshAll() async {
    final api = _activeApi;
    if (api == null) return;
    try {
      final results = await Future.wait<dynamic>([
        api.getSessions(),
        api.getInteractions(status: 'pending'),
        api.health(),
        api.authStatus(),
      ]);
      _sessions = (results[0] as List<Session>).toList();
      _sortSessions();
      _interactions = (results[1] as List<Interaction>)
          .where((interaction) => interaction.isPending)
          .toList();
      _sortInteractions();
      _health = results[2] as HealthStatus;
      _auth = results[3] as AuthStatus;
      _backgroundError = null;
      _notify();
    } on ApiException catch (error) {
      _handleBackgroundError(error);
      return;
    }
    await refreshPromptsForSessions();
    await _refreshNotificationState();
  }

  Future<void> refreshSessions() async {
    final api = _activeApi;
    if (api == null) return;
    try {
      final sessions = await api.getSessions();
      _sessions = sessions.toList();
      _sortSessions();
      _notify();
    } on ApiException catch (error) {
      _handleBackgroundError(error);
    }
  }

  Future<void> refreshInteractions() async {
    final api = _activeApi;
    if (api == null) return;
    try {
      final interactions = await api.getInteractions(status: 'pending');
      _interactions =
          interactions.where((interaction) => interaction.isPending).toList();
      _sortInteractions();
      _notify();
    } on ApiException catch (error) {
      _handleBackgroundError(error);
    }
  }

  Future<void> refreshPrompts(String sessionId) async {
    final api = _activeApi;
    if (api == null) return;
    try {
      final prompts = await api.getPrompts(sessionId);
      final sorted = prompts.toList()
        ..sort((a, b) => b.createdAt.compareTo(a.createdAt));
      _promptsBySession[sessionId] = sorted;
      _notify();
    } on ApiException catch (error) {
      _handleBackgroundError(error);
    }
  }

  Future<void> refreshPromptsForSessions() async {
    for (final session in _sessions) {
      await refreshPrompts(session.id);
    }
  }

  Future<void> loadConversation(String sessionId) async {
    final api = _activeApi;
    if (api == null) return;
    final epoch = _workstationEpoch;
    final requestId = (_conversationRequests[sessionId] ?? 0) + 1;
    _conversationRequests[sessionId] = requestId;
    final current = _conversations[sessionId] ?? const ConversationState();
    _conversations[sessionId] = current.copyWith(
      loading: true,
      loadingOlder: false,
      error: null,
    );
    _notify();
    try {
      final page = await api.getConversation(sessionId);
      if (_disposed ||
          epoch != _workstationEpoch ||
          _conversationRequests[sessionId] != requestId) {
        return;
      }
      _conversations[sessionId] = ConversationState(
        items: page.items,
        available: page.available,
        loaded: true,
        hasMore: page.hasMore,
        beforeCursor: page.beforeCursor,
        afterCursor: page.afterCursor,
      );
      _notify();
    } on ApiException catch (error) {
      if (_disposed ||
          epoch != _workstationEpoch ||
          _conversationRequests[sessionId] != requestId) {
        return;
      }
      if (error.isUnauthorized) {
        _handleUnauthorized();
        return;
      }
      final previous = _conversations[sessionId] ?? const ConversationState();
      _conversations[sessionId] = previous.copyWith(
        loading: false,
        loadingOlder: false,
        error: error.message,
      );
      _notify();
    } catch (_) {
      if (_disposed ||
          epoch != _workstationEpoch ||
          _conversationRequests[sessionId] != requestId) {
        return;
      }
      final previous = _conversations[sessionId] ?? const ConversationState();
      _conversations[sessionId] = previous.copyWith(
        loading: false,
        loadingOlder: false,
        error: 'Could not load the conversation.',
      );
      _notify();
    }
  }

  Future<void> refreshConversationDelta(String sessionId) async {
    final api = _activeApi;
    if (api == null || _phase != AppPhase.ready) return;
    final state = _conversations[sessionId];
    if (state == null || !state.loaded) return;
    if (!state.available) {
      await loadConversation(sessionId);
      return;
    }
    var cursor = state.afterCursor;
    if (cursor == null) return;
    if (!_conversationDeltaInFlight.add(sessionId)) return;
    final epoch = _workstationEpoch;
    try {
      for (var pageIndex = 0; pageIndex < 20 && cursor != null; pageIndex++) {
        final page = await api.getConversation(sessionId, after: cursor);
        if (_disposed || epoch != _workstationEpoch || _phase != AppPhase.ready) {
          return;
        }
        final current = _conversations[sessionId];
        if (current == null || !current.loaded || current.afterCursor != cursor) {
          return;
        }
        final merged = _mergeConversationItems(current.items, page.items);
        final nextAvailable = page.available;
        final nextCursor = page.afterCursor ?? current.afterCursor;
        final changed = !identical(merged, current.items) ||
            nextAvailable != current.available ||
            nextCursor != current.afterCursor ||
            current.error != null;
        _conversations[sessionId] = current.copyWith(
          items: merged,
          available: nextAvailable,
          afterCursor: nextCursor,
          error: null,
        );
        if (changed) _notify();
        final next = page.hasMore ? page.afterCursor : null;
        if (next == null || next == cursor) break;
        cursor = next;
      }
    } on ApiException catch (error) {
      if (_disposed || epoch != _workstationEpoch) return;
      if (error.isUnauthorized) {
        _handleUnauthorized();
        return;
      }
      if (error.isConflict || error.code == 'cursor_stale') {
        await loadConversation(sessionId);
      }
    } catch (_) {
      // Keep the loaded conversation on transient poll failures.
    } finally {
      _conversationDeltaInFlight.remove(sessionId);
    }
  }

  Future<void> loadOlderConversation(String sessionId) async {
    final api = _activeApi;
    if (api == null || _phase != AppPhase.ready) return;
    final state = _conversations[sessionId];
    if (state == null ||
        !state.loaded ||
        state.loading ||
        state.loadingOlder ||
        !state.hasMore) {
      return;
    }
    final cursor = state.beforeCursor;
    if (cursor == null) return;
    final epoch = _workstationEpoch;
    _conversations[sessionId] = state.copyWith(loadingOlder: true);
    _notify();
    try {
      final page = await api.getConversation(sessionId, before: cursor);
      if (_disposed || epoch != _workstationEpoch) return;
      final current = _conversations[sessionId];
      if (current == null || current.beforeCursor != cursor) return;
      final existingIds = current.items.map((item) => item.id).toSet();
      final older =
          page.items.where((item) => !existingIds.contains(item.id)).toList();
      _conversations[sessionId] = current.copyWith(
        items: [...older, ...current.items],
        hasMore: page.hasMore,
        beforeCursor: page.beforeCursor,
        loadingOlder: false,
        error: null,
      );
      _notify();
    } on ApiException catch (error) {
      if (_disposed || epoch != _workstationEpoch) return;
      if (error.isUnauthorized) {
        _handleUnauthorized();
        return;
      }
      if (error.isConflict || error.code == 'cursor_stale') {
        await loadConversation(sessionId);
        return;
      }
      final current = _conversations[sessionId];
      if (current != null) {
        _conversations[sessionId] = current.copyWith(loadingOlder: false);
        _notify();
      }
    } catch (_) {
      if (_disposed || epoch != _workstationEpoch) return;
      final current = _conversations[sessionId];
      if (current != null) {
        _conversations[sessionId] = current.copyWith(loadingOlder: false);
        _notify();
      }
    }
  }

  List<ConversationItem> _mergeConversationItems(
    List<ConversationItem> existing,
    List<ConversationItem> incoming,
  ) {
    if (incoming.isEmpty) return existing;
    final merged = existing.toList();
    final indexById = <String, int>{
      for (var index = 0; index < merged.length; index++) merged[index].id: index,
    };
    for (final item in incoming) {
      final index = indexById[item.id];
      if (index != null) {
        merged[index] = item;
      } else {
        indexById[item.id] = merged.length;
        merged.add(item);
      }
    }
    return merged;
  }

  void _sortSessions() {
    _sessions.sort((a, b) => b.lastActivity.compareTo(a.lastActivity));
  }

  void _sortInteractions() {
    _interactions.sort((a, b) => a.expiresAt.compareTo(b.expiresAt));
  }

  void _handleBackgroundError(ApiException error) {
    if (error.isUnauthorized) {
      _handleUnauthorized(message: 'Device token is no longer valid. Pair again.');
      return;
    }
    if (error.isNetwork || error.code == 'timeout') {
      _backgroundError = error.message;
      if (_connectionPhase == ConnectionPhase.connected) {
        // Realtime stream may still be alive; keep current state and surface error.
      }
      _notify();
      return;
    }
    _backgroundError = error.message;
    _notify();
  }

  // ---------------------------------------------------------------------------
  // Realtime connection
  // ---------------------------------------------------------------------------

  void _setConnectionPhase(ConnectionPhase next) {
    if (_connectionPhase == next) return;
    _connectionPhase = next;
    _notify();
  }

  void _startRealtime() {
    final api = _activeApi;
    final workstation = _activeWorkstation;
    final token = _activeToken;
    if (api == null || workstation == null || token == null) return;
    _reconnectTimer?.cancel();
    _reconnectAttempts = 0;
    _lastMessageAt = _clock();
    _setConnectionPhase(ConnectionPhase.connecting);
    _realtime.connect(baseUrl: workstation.baseUrl, token: token, since: _cursor);
  }

  void _stopRealtime() {
    _reconnectTimer?.cancel();
    _reconnectTimer = null;
    _heartbeatTimer?.cancel();
    _heartbeatTimer = null;
    _realtime.disconnect();
  }

  void _onRealtimeState(RealtimeConnectionState state) {
    if (_disposed || _phase != AppPhase.ready) return;
    switch (state) {
      case RealtimeConnectionState.connected:
        _reconnectAttempts = 0;
        _lastMessageAt = _clock();
        _setConnectionPhase(ConnectionPhase.connected);
        _heartbeatTimer?.cancel();
        _heartbeatTimer = Timer.periodic(_heartbeatInterval, (_) => _heartbeat());
      case RealtimeConnectionState.connecting:
        if (_connectionPhase != ConnectionPhase.reconnecting) {
          _setConnectionPhase(ConnectionPhase.connecting);
        }
      case RealtimeConnectionState.disconnected:
        _heartbeatTimer?.cancel();
        _heartbeatTimer = null;
        if (_phase == AppPhase.ready) _scheduleReconnect();
      case RealtimeConnectionState.revoked:
        _handleUnauthorized(message: 'This device was revoked. Pair it again to continue.');
    }
  }

  void _heartbeat() {
    if (_disposed || _phase != AppPhase.ready) return;
    _realtime.sendPing();
    final elapsed = _clock().difference(_lastMessageAt);
    if (elapsed > _staleConnectionTimeout) {
      // Force a reconnect; the resume cursor prevents missed events.
      _realtime.disconnect(notify: true);
    }
  }

  void _scheduleReconnect() {
    if (_disposed || _phase != AppPhase.ready) return;
    _setConnectionPhase(ConnectionPhase.reconnecting);
    _reconnectTimer?.cancel();
    _reconnectAttempts++;
    if (_reconnectAttempts % 3 == 0) {
      unawaited(_checkAuthOnReconnectFailure());
    }
    final index = (_reconnectAttempts - 1).clamp(0, reconnectDelays.length - 1);
    final delay = reconnectDelays[index];
    _reconnectTimer = Timer(delay, () {
      if (_disposed || _phase != AppPhase.ready) return;
      final workstation = _activeWorkstation;
      final token = _activeToken;
      if (workstation == null || token == null) return;
      _realtime.connect(baseUrl: workstation.baseUrl, token: token, since: _cursor);
    });
  }

  Future<void> _checkAuthOnReconnectFailure() async {
    final api = _activeApi;
    if (api == null) return;
    try {
      await api.authStatus();
    } on ApiException catch (error) {
      if (error.isUnauthorized) {
        _handleUnauthorized(message: 'Device token is no longer valid. Pair again.');
      }
    }
  }

  void _handleUnauthorized({String? message}) {
    if (_phase == AppPhase.unauthorized) return;
    _reconnectTimer?.cancel();
    _reconnectTimer = null;
    _heartbeatTimer?.cancel();
    _heartbeatTimer = null;
    _realtime.disconnect();
    _resetConversations();
    _activeApi?.close();
    _activeApi = null;
    _phase = AppPhase.unauthorized;
    _authMessage = message ?? 'Device authentication failed. Pair again.';
    _connectionPhase = ConnectionPhase.disconnected;
    _notify();
  }

  void _onRealtimeMessage(RealtimeMessage message) {
    if (_disposed || _phase != AppPhase.ready) return;
    _lastMessageAt = _clock();
    switch (message) {
      case SnapshotMessage(:final snapshot):
        _applySnapshot(snapshot);
      case RealtimeEventMessage(:final event):
        _applyEvent(event);
      case RealtimePingMessage():
      case RealtimePongMessage():
        break;
      case RealtimeRevokedMessage():
        _handleUnauthorized(message: 'This device was revoked. Pair it again to continue.');
    }
  }

  void _applySnapshot(Snapshot snapshot) {
    _sessions = snapshot.sessions.toList();
    _sortSessions();
    _interactions = snapshot.interactions
        .where((interaction) => interaction.isPending)
        .toList();
    _sortInteractions();
    final chronological = snapshot.events;
    _events = chronological.reversed.toList();
    _eventSeqs
      ..clear()
      ..addAll(_events.map((event) => event.seq));
    if (snapshot.cursor >= _cursor) _cursor = snapshot.cursor;
    _auth = snapshot.auth ?? _auth;
    _notify();
    for (final session in _sessions) {
      unawaited(refreshPrompts(session.id));
    }
  }

  void _applyEvent(EventRecord event) {
    if (_eventSeqs.contains(event.seq)) return;
    _eventSeqs.add(event.seq);
    _events.insert(0, event);
    if (_events.length > 500) {
      final removed = _events.removeLast();
      _eventSeqs.remove(removed.seq);
    }
    if (event.seq > _cursor) _cursor = event.seq;
    _notify();
    if (event.kind.startsWith('Prompt')) {
      _deferredPromptSessions.add(event.sessionId);
      _deferredNeedsSessions = true;
    }
    if (event.kind.startsWith('Permission') ||
        event.kind.startsWith('Interaction') ||
        event.kind == 'QuestionRequested' ||
        event.kind == 'PlanApprovalRequested') {
      _deferredNeedsInteractions = true;
      _deferredNeedsSessions = true;
    }
    if (event.kind == 'SessionTitleUpdated') {
      _deferredNeedsSessions = true;
      _deferredNeedsInteractions = true;
    }
    if (event.kind == 'SessionArchived') {
      _sessions.removeWhere((session) => session.id == event.sessionId);
      _interactions.removeWhere((interaction) => interaction.sessionId == event.sessionId);
      _deferredNeedsSessions = true;
      _deferredNeedsInteractions = true;
    }
    if (event.kind == 'SessionStarted' ||
        event.kind == 'AssistantTurnCompleted' ||
        event.kind == 'SessionEnded' ||
        event.kind == 'SessionFailed' ||
        event.kind == 'SessionDisconnected' ||
        event.kind == 'PromptSubmitted' ||
        event.kind == 'PromptConfirmed') {
      _deferredNeedsSessions = true;
    }
    if (_isConversationEvent(event.kind) &&
        (_conversations[event.sessionId]?.loaded ?? false)) {
      unawaited(refreshConversationDelta(event.sessionId));
    }
    _scheduleDeferredRefresh();
  }

  bool _isConversationEvent(String kind) {
    return kind.startsWith('Prompt') ||
        kind == 'ToolExecutionStarted' ||
        kind == 'ToolExecutionCompleted' ||
        kind == 'ToolExecutionFailed' ||
        kind == 'AssistantTurnCompleted' ||
        kind == 'PermissionRequested' ||
        kind == 'QuestionRequested' ||
        kind == 'PlanApprovalRequested' ||
        kind == 'TaskCompleted' ||
        kind == 'SessionStarted' ||
        kind == 'SessionEnded' ||
        kind == 'SessionFailed' ||
        kind == 'SessionDisconnected';
  }

  void _scheduleDeferredRefresh() {
    _refreshTimer?.cancel();
    _refreshTimer = Timer(const Duration(milliseconds: 120), () {
      _refreshTimer = null;
      if (_disposed || _phase != AppPhase.ready) return;
      final needsSessions = _deferredNeedsSessions;
      final needsInteractions = _deferredNeedsInteractions;
      final promptSessions = Set<String>.from(_deferredPromptSessions);
      _deferredNeedsSessions = false;
      _deferredNeedsInteractions = false;
      _deferredPromptSessions.clear();
      if (needsSessions) unawaited(refreshSessions());
      if (needsInteractions) unawaited(refreshInteractions());
      for (final sessionId in promptSessions) {
        unawaited(refreshPrompts(sessionId));
      }
    });
  }

  // ---------------------------------------------------------------------------
  // Mutations
  // ---------------------------------------------------------------------------

  Future<Interaction> respondInteraction(
    String interactionId,
    String action, {
    String? message,
  }) async {
    final api = _activeApi;
    if (api == null) {
      throw const ApiException(null, 'unauthorized', 'Not connected to a workstation');
    }
    final interaction = interactionById(interactionId);
    if (interaction == null) {
      throw const ApiException(null, 'interaction_not_found', 'This request is no longer pending');
    }
    if (_respondingIds.contains(interactionId)) {
      throw const ApiException(null, 'busy', 'Response is already in progress');
    }
    _respondingIds.add(interactionId);
    _notify();
    try {
      final updated = await api.respondInteraction(
        interactionId: interactionId,
        sessionId: interaction.sessionId,
        action: action,
        message: action == 'reject' || action == 'revise' ? message : null,
      );
      _interactions.removeWhere((item) => item.id == interactionId);
      _notify();
      unawaited(refreshInteractions());
      unawaited(refreshSessions());
      return updated;
    } on ApiException catch (error) {
      if (error.isUnauthorized) _handleUnauthorized();
      if (error.isConflict || error.isGone) {
        unawaited(refreshInteractions());
      }
      rethrow;
    } finally {
      _respondingIds.remove(interactionId);
      _notify();
    }
  }

  Future<Interaction> respondQuestion(
    Interaction interaction,
    Map<String, String> answers,
  ) async {
    final api = _activeApi;
    if (api == null) {
      throw const ApiException(null, 'unauthorized', 'Not connected to a workstation');
    }
    if (_respondingIds.contains(interaction.id)) {
      throw const ApiException(null, 'busy', 'Response is already in progress');
    }
    _respondingIds.add(interaction.id);
    _notify();
    try {
      final updated = await api.respondInteraction(
        interactionId: interaction.id,
        sessionId: interaction.sessionId,
        action: 'answer',
        answers: answers,
      );
      _interactions.removeWhere((item) => item.id == interaction.id);
      _notify();
      unawaited(refreshInteractions());
      return updated;
    } on ApiException catch (error) {
      if (error.isUnauthorized) _handleUnauthorized();
      rethrow;
    } finally {
      _respondingIds.remove(interaction.id);
      _notify();
    }
  }

  Future<List<String>> fetchProjects() async {
    final api = _activeApi;
    if (api == null) {
      throw const ApiException(null, 'unauthorized', 'Not connected to a workstation');
    }
    try {
      return await api.getProjects();
    } on ApiException catch (error) {
      if (error.isUnauthorized) _handleUnauthorized();
      rethrow;
    }
  }

  Future<SessionCreationResult> createSession({
    required String project,
    required String prompt,
    String? clientRequestId,
  }) async {
    final api = _activeApi;
    if (api == null) {
      throw const ApiException(null, 'unauthorized', 'Not connected to a workstation');
    }
    if (project.trim().isEmpty) {
      throw const ApiException(null, 'invalid_project', 'Project must not be empty');
    }
    if (prompt.trim().isEmpty) {
      throw const ApiException(null, 'invalid_prompt', 'Prompt must not be empty');
    }
    try {
      final result = await api.createSession(
        project: project.trim(),
        prompt: prompt,
        clientRequestId: clientRequestId ?? _newRequestId(),
      );
      if (result.session != null) {
        _sessions.removeWhere((session) => session.id == result.session!.id);
        _sessions.add(result.session!);
        _sortSessions();
        _notify();
      }
      unawaited(refreshSessions());
      return result;
    } on ApiException catch (error) {
      if (error.isUnauthorized) _handleUnauthorized();
      rethrow;
    }
  }

  Future<void> archiveSession(String sessionId) async {
    final api = _activeApi;
    if (api == null) {
      throw const ApiException(null, 'unauthorized', 'Not connected to a workstation');
    }
    try {
      await api.archiveSession(sessionId);
      _sessions.removeWhere((session) => session.id == sessionId);
      _interactions.removeWhere((interaction) => interaction.sessionId == sessionId);
      _notify();
      unawaited(refreshSessions());
    } on ApiException catch (error) {
      if (error.isUnauthorized) _handleUnauthorized();
      rethrow;
    }
  }

  Future<PromptRecord> submitPrompt(
    String sessionId,
    String prompt, {
    String? clientRequestId,
    List<String> attachmentIds = const [],
  }) async {
    final api = _activeApi;
    if (api == null) {
      throw const ApiException(null, 'unauthorized', 'Not connected to a workstation');
    }
    if (prompt.trim().isEmpty && attachmentIds.isEmpty) {
      throw const ApiException(null, 'invalid_prompt', 'Prompt must not be empty');
    }
    if (_sendingSessions.contains(sessionId)) {
      throw const ApiException(null, 'busy', 'A prompt is already being sent to this session');
    }
    _sendingSessions.add(sessionId);
    _notify();
    try {
      final result = await api.submitPrompt(
        sessionId: sessionId,
        prompt: prompt,
        clientRequestId: clientRequestId ?? _newRequestId(),
        attachmentIds: attachmentIds,
      );
      final list = List<PromptRecord>.from(_promptsBySession[sessionId] ?? const []);
      list.removeWhere((item) => item.id == result.prompt.id);
      list.insert(0, result.prompt);
      list.sort((a, b) => b.createdAt.compareTo(a.createdAt));
      _promptsBySession[sessionId] = list;
      await clearDraft(sessionId);
      _notify();
      unawaited(refreshPrompts(sessionId));
      return result.prompt;
    } on ApiException catch (error) {
      if (error.isUnauthorized) _handleUnauthorized();
      rethrow;
    } finally {
      _sendingSessions.remove(sessionId);
      _notify();
    }
  }

  String retryPromptText(PromptRecord prompt) => prompt.prompt;

  Future<AttachmentInfo> uploadAttachment(
    String sessionId, {
    required String filename,
    required String mediaType,
    required Uint8List bytes,
  }) async {
    final api = _activeApi;
    if (api == null) {
      throw const ApiException(null, 'unauthorized', 'Not connected to a workstation');
    }
    try {
      return await api.uploadAttachment(
        sessionId,
        filename: filename,
        mediaType: mediaType,
        bytes: bytes,
      );
    } on ApiException catch (error) {
      if (error.isUnauthorized) _handleUnauthorized();
      rethrow;
    }
  }

  Future<Uint8List> loadMediaBytes(
    String sessionId,
    String mediaId, {
    bool attachment = false,
  }) {
    final key = '${attachment ? 'a' : 'm'}:$sessionId:$mediaId';
    final cached = _mediaCache[key];
    if (cached != null) return cached;
    final api = _activeApi;
    if (api == null) {
      return Future.error(
        const ApiException(null, 'unauthorized', 'Not connected to a workstation'),
      );
    }
    final future = (attachment
            ? api.getAttachmentBytes(sessionId, mediaId)
            : api.getMediaBytes(sessionId, mediaId))
        .catchError((Object error) {
      _mediaCache.remove(key);
      if (error is ApiException && error.isUnauthorized) _handleUnauthorized();
      throw error;
    });
    _mediaCache[key] = future;
    return future;
  }

  @override
  void dispose() {
    _disposed = true;
    _reconnectTimer?.cancel();
    _heartbeatTimer?.cancel();
    _refreshTimer?.cancel();
    _messageSub?.cancel();
    _stateSub?.cancel();
    unawaited(_realtime.dispose());
    _activeApi?.close();
    super.dispose();
  }
}
