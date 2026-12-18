import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter/material.dart' show ThemeMode;
import 'package:flutter_test/flutter_test.dart';
import 'package:http/testing.dart';

import 'package:claude_remote_control/controllers/app_controller.dart';
import 'package:claude_remote_control/models/models.dart';
import 'package:claude_remote_control/services/api_client.dart';

import 'fakes.dart';

Future<void> settle([int milliseconds = 20]) =>
    Future<void>.delayed(Duration(milliseconds: milliseconds));

class ControllerHarness {
  ControllerHarness({FakeBackend? backend, FakeRealtimeClient? realtime})
      : backend = backend ?? FakeBackend(),
        realtime = realtime ?? FakeRealtimeClient();

  final FakeBackend backend;
  final FakeRealtimeClient realtime;
  final credentials = MemoryCredentialStore();
  final preferences = MemoryPreferencesStore();
  late AppController controller;

  AppController build({
    bool autoConnect = true,
    List<Duration>? reconnectDelays,
    MockClient Function()? clientFactory,
  }) {
    controller = AppController(
      credentials: credentials,
      preferences: preferences,
      realtimeFactory: () => realtime,
      httpClientFactory: clientFactory ?? backend.client,
      reconnectDelays: reconnectDelays ?? const [Duration(milliseconds: 10)],
      heartbeatInterval: const Duration(hours: 1),
      staleConnectionTimeout: const Duration(hours: 1),
    );
    return controller;
  }
}

void main() {
  test('pairing stores token securely and loads initial state', () async {
    final backend = FakeBackend()
      ..sessions = [makeSession()];
    final realtime = FakeRealtimeClient();
    final harness = ControllerHarness(backend: backend, realtime: realtime);
    harness.build();
    await harness.controller.init();
    expect(harness.controller.phase, AppPhase.needsPairing);

    await harness.controller.pair(
      baseUrl: backend.baseUrl,
      code: 'ABCD-EFGH',
      deviceName: 'Pixel 9',
    );
    await settle();

    expect(harness.controller.phase, AppPhase.ready);
    expect(harness.controller.sessions, hasLength(1));
    expect(harness.credentials.tokens[backend.baseUrl], 'paired-token');
    expect(harness.preferences.values['crc_active_workstation_v1'], backend.baseUrl);
    expect(harness.controller.activeWorkstation?.deviceName, 'Pixel 9');
    expect(realtime.connectCalls, hasLength(1));
    expect(realtime.connectCalls.first.token, 'paired-token');
    expect(realtime.connectCalls.first.since, 0);
    expect(harness.controller.connectionPhase, ConnectionPhase.connected);
    harness.controller.dispose();
  });

  test('pairing rejects invalid code and leaves no credentials', () async {
    final backend = FakeBackend()..pairCode = 'ZZZZ-ZZZZ';
    final harness = ControllerHarness(backend: backend);
    harness.build();
    await harness.controller.init();
    await expectLater(
      harness.controller.pair(baseUrl: backend.baseUrl, code: 'ABCD-EFGH', deviceName: 'Phone'),
      throwsA(isA<ApiException>().having((e) => e.statusCode, 'status', 400)),
    );
    expect(harness.controller.phase, AppPhase.needsPairing);
    expect(harness.controller.isPairing, isFalse);
    expect(harness.credentials.tokens, isEmpty);
    expect(harness.preferences.values.containsKey('crc_workstations_v1'), isFalse);
    harness.controller.dispose();
  });

  test('init restores stored workstation, token, theme and notification prefs', () async {
    final backend = FakeBackend()
      ..validToken = 'stored-token'
      ..sessions = [makeSession()];
    final realtime = FakeRealtimeClient();
    final harness = ControllerHarness(backend: backend, realtime: realtime);
    final workstation = Workstation(
      id: backend.baseUrl,
      baseUrl: backend.baseUrl,
      deviceId: 'device-1',
      deviceName: 'Stored phone',
      pairedAt: DateTime.fromMillisecondsSinceEpoch(1000),
    );
    harness.credentials.tokens[backend.baseUrl] = 'stored-token';
    harness.preferences.values['crc_workstations_v1'] = jsonEncode([workstation.toJson()]);
    harness.preferences.values['crc_active_workstation_v1'] = backend.baseUrl;
    harness.preferences.values['crc_theme_mode_v1'] = 'dark';
    harness.preferences.values['crc_notification_prefs_v1'] = jsonEncode({
      'privacy_safe_content': true,
      'include_project_name': false,
      'quiet_hours_enabled': true,
      'quiet_hours_start': 1320,
      'quiet_hours_end': 420,
    });
    harness.build();
    await harness.controller.init();
    await settle();

    expect(harness.controller.phase, AppPhase.ready);
    expect(harness.controller.themeMode, ThemeMode.dark);
    expect(harness.controller.notificationPreferences.quietHoursEnabled, isTrue);
    expect(harness.controller.auth?.deviceName, 'Pixel test');
    expect(realtime.connectCalls.single.token, 'stored-token');
    expect(harness.controller.sessions, hasLength(1));
    harness.controller.dispose();
  });

  test('snapshot, live events and deferred refresh update state and cursor', () async {
    final backend = FakeBackend()..sessions = [];
    final realtime = FakeRealtimeClient();
    final harness = ControllerHarness(backend: backend, realtime: realtime);
    harness.build();
    await harness.controller.init();
    await harness.controller.pair(baseUrl: backend.baseUrl, code: 'ABCD-EFGH', deviceName: 'Phone');
    await settle();

    final interaction = makeInteraction();
    final session = makeSession();
    realtime.emitSnapshot(
      Snapshot(
        sessions: [session],
        events: [
          EventRecord(seq: 4, tsMs: 1000, sessionId: session.id, kind: 'SessionStarted', summary: 'started', detail: null),
        ],
        interactions: [interaction],
        cursor: 5,
        auth: const AuthStatus(authenticated: true, local: false, deviceId: 'device-1', deviceName: 'Phone'),
      ),
    );
    await settle();
    expect(harness.controller.sessions.single.id, session.id);
    expect(harness.controller.pendingInteractions.single.id, interaction.id);
    expect(harness.controller.events.single.seq, 4);
    expect(harness.controller.cursor, 5);

    backend.interactions = [interaction, makeInteraction(id: 'interaction-2')];
    backend.sessions = [session];
    realtime.emitEvent(
      EventRecord(
        seq: 6,
        tsMs: 2000,
        sessionId: session.id,
        kind: 'PermissionRequested',
        summary: 'new permission',
        detail: null,
      ),
    );
    await settle(250);
    expect(harness.controller.cursor, 6);
    expect(harness.controller.events.first.seq, 6);
    expect(harness.controller.pendingInteractions, hasLength(2));

    // Duplicate sequence numbers are ignored.
    realtime.emitEvent(
      EventRecord(seq: 6, tsMs: 2000, sessionId: session.id, kind: 'PermissionRequested', summary: 'dup', detail: null),
    );
    await settle();
    expect(harness.controller.events.where((event) => event.seq == 6), hasLength(1));
    harness.controller.dispose();
  });

  test('connection loss keeps approvals and drafts, reconnects from cursor', () async {
    final backend = FakeBackend()
      ..sessions = [makeSession()]
      ..interactions = [makeInteraction()];
    final realtime = FakeRealtimeClient();
    final harness = ControllerHarness(backend: backend, realtime: realtime);
    harness.build(reconnectDelays: const [Duration(milliseconds: 5)]);
    await harness.controller.init();
    await harness.controller.pair(baseUrl: backend.baseUrl, code: 'ABCD-EFGH', deviceName: 'Phone');
    await settle();
    realtime.emitSnapshot(
      Snapshot(
        sessions: backend.sessions,
        events: const [],
        interactions: backend.interactions,
        cursor: 7,
        auth: const AuthStatus(authenticated: true, local: false, deviceId: 'device-1', deviceName: 'Phone'),
      ),
    );
    harness.controller.updateDraft('session-1', 'unsent draft text');
    await settle();

    realtime.emitDisconnected();
    await settle(5);
    expect(harness.controller.connectionPhase, ConnectionPhase.reconnecting);
    expect(harness.controller.pendingInteractions, hasLength(1));
    expect(harness.controller.draftFor('session-1'), 'unsent draft text');

    await settle(40);
    expect(realtime.connectCalls.length, greaterThanOrEqualTo(2));
    expect(realtime.connectCalls.last.since, 7);
    realtime.emitConnected();
    await settle();
    expect(harness.controller.connectionPhase, ConnectionPhase.connected);
    expect(harness.controller.pendingInteractions, hasLength(1));

    realtime.emitRevoked();
    await settle();
    expect(harness.controller.phase, AppPhase.unauthorized);
    expect(harness.controller.authMessage, contains('revoked'));
    final callsAfterRevoke = realtime.connectCalls.length;
    await settle(40);
    expect(realtime.connectCalls.length, callsAfterRevoke);
    harness.controller.dispose();
  });

  test('401 from API marks session unauthorized', () async {
    final backend = FakeBackend()
      ..sessions = [makeSession()];
    final realtime = FakeRealtimeClient();
    final harness = ControllerHarness(backend: backend, realtime: realtime);
    harness.build();
    await harness.controller.init();
    await harness.controller.pair(baseUrl: backend.baseUrl, code: 'ABCD-EFGH', deviceName: 'Phone');
    await settle();
    backend.validToken = 'rotated-token';
    await harness.controller.refreshSessions();
    expect(harness.controller.phase, AppPhase.unauthorized);
    expect(harness.controller.authMessage, isNotNull);
    harness.controller.dispose();
  });

  test('interaction responses prevent duplicates and send exact action', () async {
    final backend = FakeBackend()
      ..sessions = [makeSession()]
      ..interactions = [makeInteraction()]
      ..respondDelay = const Duration(milliseconds: 40);
    final harness = ControllerHarness(backend: backend);
    harness.build();
    await harness.controller.init();
    await harness.controller.pair(baseUrl: backend.baseUrl, code: 'ABCD-EFGH', deviceName: 'Phone');
    await settle();
    expect(harness.controller.pendingInteractions, hasLength(1));

    final pending = harness.controller.respondInteraction('interaction-1', 'approve');
    expect(harness.controller.respondingIds.contains('interaction-1'), isTrue);
    await expectLater(
      harness.controller.respondInteraction('interaction-1', 'reject'),
      throwsA(isA<ApiException>().having((e) => e.code, 'code', 'busy')),
    );
    final updated = await pending;
    expect(updated.status, InteractionStatus.approved);
    expect(backend.respondBodies, hasLength(1));
    expect(backend.respondBodies.single['action'], 'approve');
    expect(backend.respondBodies.single.containsKey('message'), isFalse);
    expect(harness.controller.pendingInteractions, isEmpty);
    expect(harness.controller.respondingIds, isEmpty);

    // Server-side expiry error propagates and refreshes pending state.
    backend.interactions = [makeInteraction(id: 'interaction-2')];
    await harness.controller.refreshInteractions();
    backend.nextRespondStatus = 410;
    backend.nextRespondMessage = 'interaction has expired';
    await expectLater(
      harness.controller.respondInteraction('interaction-2', 'reject', message: 'no'),
      throwsA(isA<ApiException>()
          .having((e) => e.statusCode, 'status', 410)
          .having((e) => e.message, 'message', 'interaction has expired')),
    );
    expect(harness.controller.respondingIds, isEmpty);
    harness.controller.dispose();
  });

  test('prompt submission clears draft on success and keeps it on network failure', () async {
    final backend = FakeBackend()
      ..sessions = [makeSession()]
      ..nextPromptStatus = PromptStatus.submitted;
    final harness = ControllerHarness(backend: backend);
    harness.build();
    await harness.controller.init();
    await harness.controller.pair(baseUrl: backend.baseUrl, code: 'ABCD-EFGH', deviceName: 'Phone');
    await settle();
    harness.controller.updateDraft('session-1', '  run the tests  ');

    final prompt = await harness.controller.submitPrompt('session-1', 'run the tests');
    expect(prompt.status, PromptStatus.submitted);
    expect(backend.promptBodies.last['prompt'], 'run the tests');
    expect(harness.controller.draftFor('session-1'), isEmpty);
    expect(harness.controller.promptsFor('session-1').first.id, prompt.id);

    harness.controller.updateDraft('session-1', 'keep me');
    backend.networkDown = true;
    await expectLater(
      harness.controller.submitPrompt('session-1', 'keep me'),
      throwsA(isA<ApiException>().having((e) => e.isNetwork, 'network', isTrue)),
    );
    expect(harness.controller.draftFor('session-1'), 'keep me');
    expect(harness.controller.sendingSessions, isEmpty);
    harness.controller.dispose();
  });

  test('drafts, theme and notification preferences persist across controllers', () async {
    final backend = FakeBackend()
      ..sessions = [makeSession()];
    final harness = ControllerHarness(backend: backend);
    harness.build();
    await harness.controller.init();
    await harness.controller.pair(baseUrl: backend.baseUrl, code: 'ABCD-EFGH', deviceName: 'Phone');
    await settle();
    harness.controller.updateDraft('session-1', 'persisted draft');
    await harness.controller.setThemeMode(ThemeMode.light);
    expect(harness.controller.groupConversationActivity, isTrue);
    await harness.controller.setGroupConversationActivity(false);
    await harness.controller.setNotificationPreferences(
      const NotificationPreferences(
        privacySafeContent: false,
        includeProjectName: true,
        quietHoursEnabled: true,
        quietHoursStartMinutes: 23 * 60,
        quietHoursEndMinutes: 6 * 60,
      ),
    );
    harness.controller.dispose();

    final realtime2 = FakeRealtimeClient();
    final restored = ControllerHarness(backend: backend, realtime: realtime2)
      ..credentials.tokens.addAll(harness.credentials.tokens)
      ..preferences.values.addAll(harness.preferences.values);
    restored.build();
    await restored.controller.init();
    await settle();
    await restored.controller.loadDraft('session-1');
    expect(restored.controller.draftFor('session-1'), 'persisted draft');
    expect(restored.controller.themeMode, ThemeMode.light);
    expect(restored.controller.groupConversationActivity, isFalse);
    expect(restored.controller.notificationPreferences.includeProjectName, isTrue);
    expect(restored.controller.notificationPreferences.privacySafeContent, isFalse);
    expect(restored.controller.notificationPreferences.quietHoursStartMinutes, 1380);
    restored.controller.dispose();
  });

  test('multiple workstations can pair, switch, and be removed with revocation', () async {
    final backendA = FakeBackend(baseUrl: 'http://a.test:8787')
      ..pairedToken = 'token-a'
      ..sessions = [makeSession(id: 'session-a', project: 'project-a')];
    final backendB = FakeBackend(baseUrl: 'http://b.test:8787')
      ..pairedToken = 'token-b'
      ..sessions = [makeSession(id: 'session-b', project: 'project-b')];
    final realtime = FakeRealtimeClient();
    final credentials = MemoryCredentialStore();
    final preferences = MemoryPreferencesStore();
    final controller = AppController(
      credentials: credentials,
      preferences: preferences,
      realtimeFactory: () => realtime,
      httpClientFactory: () => MockClient((request) async {
        if (request.url.host == 'a.test') return backendA.handle(request);
        if (request.url.host == 'b.test') return backendB.handle(request);
        throw Exception('unexpected host');
      }),
      reconnectDelays: const [Duration(milliseconds: 10)],
      heartbeatInterval: const Duration(hours: 1),
      staleConnectionTimeout: const Duration(hours: 1),
    );
    await controller.init();
    await controller.pair(baseUrl: backendA.baseUrl, code: 'ABCD-EFGH', deviceName: 'Phone A');
    await settle();
    expect(controller.sessions.single.id, 'session-a');

    await controller.pair(baseUrl: backendB.baseUrl, code: 'ABCD-EFGH', deviceName: 'Phone B');
    await settle();
    expect(controller.sessions.single.id, 'session-b');
    expect(controller.workstations, hasLength(2));
    expect(credentials.tokens['http://a.test:8787'], 'token-a');
    expect(credentials.tokens['http://b.test:8787'], 'token-b');
    expect(preferences.values['crc_active_workstation_v1'], 'http://b.test:8787');

    await controller.switchWorkstation('http://a.test:8787');
    await settle();
    expect(controller.sessions.single.id, 'session-a');
    expect(realtime.connectCalls.last.baseUrl, 'http://a.test:8787');
    expect(realtime.connectCalls.last.token, 'token-a');
    expect(preferences.values['crc_active_workstation_v1'], 'http://a.test:8787');

    await controller.removeWorkstation('http://b.test:8787');
    expect(controller.workstations, hasLength(1));
    expect(credentials.tokens.containsKey('http://b.test:8787'), isFalse);
    expect(backendB.requests.any((r) => r.method == 'DELETE' && r.url.contains('/devices/device-1')), isTrue);

    await controller.unpairActiveDevice();
    await settle();
    expect(controller.workstations, isEmpty);
    expect(controller.phase, AppPhase.needsPairing);
    expect(backendA.requests.any((r) => r.method == 'DELETE' && r.url.contains('/devices/device-1')), isTrue);
    controller.dispose();
  });

  test('device revocation failure keeps workstation so token is not orphaned', () async {
    final backend = FakeBackend()..validToken = 't';
    final realtime = FakeRealtimeClient();
    final harness = ControllerHarness(backend: backend, realtime: realtime);
    harness.build();
    await harness.controller.init();
    await harness.controller.pair(baseUrl: backend.baseUrl, code: 'ABCD-EFGH', deviceName: 'Phone');
    await settle();
    backend.networkDown = true;
    await expectLater(
      harness.controller.unpairActiveDevice(),
      throwsA(isA<ApiException>().having((e) => e.isNetwork, 'network', isTrue)),
    );
    expect(harness.controller.workstations, hasLength(1));
    expect(harness.credentials.tokens, isNotEmpty);
    harness.controller.dispose();
  });
  test('notification settings sync, session prefs, and test delivery', () async {
    final backend = FakeBackend()..sessions = [makeSession()];
    final harness = ControllerHarness(backend: backend);
    harness.build();
    await harness.controller.init();
    await harness.controller.pair(baseUrl: backend.baseUrl, code: 'ABCD-EFGH', deviceName: 'Phone');
    await settle();

    expect(harness.controller.notificationServerState?.providerConfigured, isTrue);
    expect(harness.controller.notificationServerState?.provider, 'capture');

    await harness.controller.setNotificationPreferences(
      const NotificationPreferences(
        privacySafeContent: false,
        includeProjectName: true,
        quietHoursEnabled: true,
        quietHoursStartMinutes: 120,
        quietHoursEndMinutes: 300,
      ),
    );
    expect(backend.notificationSettings['privacy_safe_content'], false);
    expect(backend.notificationSettings['include_project_name'], true);
    expect(backend.notificationSettings['quiet_hours_enabled'], true);
    expect(backend.notificationSettings['quiet_hours_start_minutes'], 120);
    expect(backend.notificationSettings['quiet_hours_end_minutes'], 300);

    final prefs = await harness.controller.updateSessionNotificationPrefs(
      'session-1',
      muted: true,
      remindersEnabled: false,
    );
    expect(prefs.muted, isTrue);
    expect(harness.controller.sessionNotificationPrefsFor('session-1').muted, isTrue);
    expect(harness.controller.sessionNotificationPrefsFor('session-1').remindersEnabled, isFalse);
    expect(backend.sessionNotificationPrefs['session-1']?['muted'], isTrue);
    expect(backend.sessionNotificationPrefs['session-1']?['reminders_enabled'], isFalse);

    await harness.controller.sendTestNotification();
    expect(backend.testNotificationCalls, 1);
    expect(harness.controller.sendingTestNotification, isFalse);

    backend.failTestNotification = true;
    await expectLater(
      harness.controller.sendTestNotification(),
      throwsA(isA<ApiException>().having((e) => e.statusCode, 'status', 502)),
    );
    expect(harness.controller.sendingTestNotification, isFalse);
    harness.controller.dispose();
  });

  test('question and plan request events refresh pending interactions', () async {
    final backend = FakeBackend()..sessions = [makeSession()];
    final realtime = FakeRealtimeClient();
    final harness = ControllerHarness(backend: backend, realtime: realtime);
    harness.build();
    await harness.controller.init();
    await harness.controller.pair(
      baseUrl: backend.baseUrl,
      code: 'ABCD-EFGH',
      deviceName: 'Phone',
    );
    await settle();
    expect(harness.controller.pendingInteractions, isEmpty);

    final question = makeInteraction(
      id: 'q-1',
      kind: 'question',
      toolName: 'AskUserQuestion',
      summary: 'AskUserQuestion: Pick one',
      toolInput: {
        'questions': [
          {
            'question': 'Pick one',
            'header': 'Pick',
            'options': [
              {'label': 'A', 'description': ''},
              {'label': 'B', 'description': ''},
            ],
            'multiSelect': false,
          },
        ],
      },
    );
    backend.interactions = [question];
    realtime.emitEvent(
      EventRecord(
        seq: 1,
        tsMs: 1,
        sessionId: 'session-1',
        kind: 'QuestionRequested',
        summary: 'AskUserQuestion: Pick one',
        detail: null,
      ),
    );
    await settle(250);
    expect(harness.controller.pendingInteractions.single.id, 'q-1');

    final plan = makeInteraction(
      id: 'p-1',
      kind: 'plan',
      toolName: 'ExitPlanMode',
      summary: 'ExitPlanMode: # Mock plan',
      toolInput: {'plan': '# Mock plan\n\n- step'},
    );
    backend.interactions = [plan];
    realtime.emitEvent(
      EventRecord(
        seq: 2,
        tsMs: 2,
        sessionId: 'session-1',
        kind: 'PlanApprovalRequested',
        summary: 'ExitPlanMode: # Mock plan',
        detail: null,
      ),
    );
    await settle(250);
    expect(harness.controller.pendingInteractions.single.id, 'p-1');
    harness.controller.dispose();
  });

  test('conversation loads, paginates, merges deltas, and reacts to events', () async {
    final base = DateTime(2026, 12, 17, 10, 0, 0);
    final backend = FakeBackend()
      ..sessions = [makeSession()]
      ..conversations['session-1'] = [
        for (var i = 0; i < 60; i++)
          makeUserMessage(
            'user:u$i',
            'Message $i',
            tsMs: base.add(Duration(seconds: i)).millisecondsSinceEpoch,
          ),
      ];
    final realtime = FakeRealtimeClient();
    final harness = ControllerHarness(backend: backend, realtime: realtime);
    harness.build();
    await harness.controller.init();
    await harness.controller.pair(
      baseUrl: backend.baseUrl,
      code: 'ABCD-EFGH',
      deviceName: 'Phone',
    );
    await settle();

    expect(harness.controller.conversationFor('session-1').loaded, isFalse);
    await harness.controller.loadConversation('session-1');
    var state = harness.controller.conversationFor('session-1');
    expect(state.loaded, isTrue);
    expect(state.available, isTrue);
    expect(state.items, hasLength(50));
    expect(state.hasMore, isTrue);
    expect(state.items.first.id, 'user:u10');
    expect(state.afterCursor, 'idx:60');

    await harness.controller.loadOlderConversation('session-1');
    state = harness.controller.conversationFor('session-1');
    expect(state.items, hasLength(60));
    expect(state.items.first.id, 'user:u0');
    expect(state.hasMore, isFalse);
    expect(backend.conversationBeforeCalls, 1);

    backend.conversations['session-1']!.add(
      makeAssistantMessage(
        'assistant:m1',
        const [ConversationBlock(type: 'text', text: 'New reply')],
        messageId: 'm1',
        tsMs: base.add(const Duration(seconds: 70)).millisecondsSinceEpoch,
      ),
    );
    await harness.controller.refreshConversationDelta('session-1');
    state = harness.controller.conversationFor('session-1');
    expect(state.items, hasLength(61));
    expect(state.items.last.id, 'assistant:m1');
    expect(backend.conversationAfterCalls, 1);

    backend.conversations['session-1']!.add(
      makeUserMessage(
        'user:u61',
        'Follow up',
        tsMs: base.add(const Duration(seconds: 80)).millisecondsSinceEpoch,
      ),
    );
    realtime.emitEvent(
      EventRecord(
        seq: 1,
        tsMs: 1,
        sessionId: 'session-1',
        kind: 'AssistantTurnCompleted',
        summary: 'done',
        detail: null,
      ),
    );
    await settle(250);
    expect(harness.controller.conversationFor('session-1').items, hasLength(62));

    backend.nextConversationErrorStatus = 409;
    backend.nextConversationErrorMessage = 'cursor stale';
    backend.conversations['session-1'] = [
      makeUserMessage(
        'user:new',
        'Replaced transcript',
        tsMs: base.add(const Duration(seconds: 90)).millisecondsSinceEpoch,
      ),
    ];
    await harness.controller.refreshConversationDelta('session-1');
    state = harness.controller.conversationFor('session-1');
    expect(state.items.single.id, 'user:new');
    expect(state.error, isNull);

    backend.conversationAvailable = false;
    await harness.controller.loadConversation('session-1');
    expect(harness.controller.conversationFor('session-1').available, isFalse);
    expect(harness.controller.conversationFor('session-1').items, isEmpty);

    harness.controller.dispose();
  });

  test('attachments upload, media bytes cache, and attachment-only prompts', () async {
    final backend = FakeBackend()..sessions = [makeSession()];
    final harness = ControllerHarness(backend: backend);
    harness.build();
    await harness.controller.init();
    await harness.controller.pair(
      baseUrl: backend.baseUrl,
      code: 'ABCD-EFGH',
      deviceName: 'Phone',
    );
    await settle();

    final bytes = Uint8List.fromList([1, 2, 3, 4]);
    final uploaded = await harness.controller.uploadAttachment(
      'session-1',
      filename: 'notes.txt',
      mediaType: 'text/plain',
      bytes: bytes,
    );
    expect(uploaded.filename, 'notes.txt');
    expect(backend.attachmentBytes[uploaded.id], bytes);

    expect(
      await harness.controller.loadMediaBytes('session-1', uploaded.id, attachment: true),
      bytes,
    );
    expect(
      await harness.controller.loadMediaBytes('session-1', uploaded.id, attachment: true),
      bytes,
    );
    expect(
      backend.requests
          .where((request) =>
              request.method == 'GET' &&
              request.url.contains('/attachments/${uploaded.id}'))
          .length,
      1,
    );

    backend.mediaBytes['media-1'] = bytes;
    expect(await harness.controller.loadMediaBytes('session-1', 'media-1'), bytes);
    await expectLater(
      harness.controller.loadMediaBytes('session-1', 'missing'),
      throwsA(isA<ApiException>().having((e) => e.statusCode, 'status', 404)),
    );
    backend.mediaBytes['missing'] = bytes;
    expect(await harness.controller.loadMediaBytes('session-1', 'missing'), bytes);

    final prompt = await harness.controller.submitPrompt(
      'session-1',
      '',
      attachmentIds: [uploaded.id],
    );
    expect(prompt.prompt, 'Please inspect the attached file(s).');
    expect(prompt.attachments.single.id, uploaded.id);
    expect(await harness.controller.loadMediaBytes('session-1', 'media-1'), bytes);

    await expectLater(
      harness.controller.submitPrompt('session-1', '   '),
      throwsA(isA<ApiException>().having((e) => e.code, 'code', 'invalid_prompt')),
    );
    harness.controller.dispose();
  });

  test('unconfigured notification provider is surfaced and test send fails cleanly', () async {
    final backend = FakeBackend()
      ..notificationProviderConfigured = false
      ..sessions = [makeSession()];
    final harness = ControllerHarness(backend: backend);
    harness.build();
    await harness.controller.init();
    await harness.controller.pair(baseUrl: backend.baseUrl, code: 'ABCD-EFGH', deviceName: 'Phone');
    await settle();
    expect(harness.controller.notificationServerState?.providerConfigured, isFalse);
    expect(harness.controller.notificationServerState?.enabled, isFalse);
    await expectLater(
      harness.controller.sendTestNotification(),
      throwsA(isA<ApiException>().having((e) => e.code, 'code', 'provider_not_configured')),
    );
    harness.controller.dispose();
  });


  test('empty conversation delta does not notify listeners', () async {
    final backend = FakeBackend()
      ..sessions = [makeSession()]
      ..conversations['session-1'] = [
        makeUserMessage('user:u1', 'Hello'),
      ];
    final harness = ControllerHarness(backend: backend);
    harness.build();
    await harness.controller.init();
    await harness.controller.pair(
      baseUrl: backend.baseUrl,
      code: 'ABCD-EFGH',
      deviceName: 'Phone',
    );
    await settle();
    await harness.controller.loadConversation('session-1');
    await settle();
    var notifications = 0;
    harness.controller.addListener(() => notifications++);

    await harness.controller.refreshConversationDelta('session-1');
    expect(notifications, 0);

    backend.conversations['session-1']!.add(
      makeUserMessage('user:u2', 'New message'),
    );
    await harness.controller.refreshConversationDelta('session-1');
    expect(notifications, 1);
    expect(
      harness.controller.conversationFor('session-1').items.map((item) => item.id),
      ['user:u1', 'user:u2'],
    );
    harness.controller.dispose();
  });
}
