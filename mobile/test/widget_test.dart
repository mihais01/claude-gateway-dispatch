import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:claude_remote_control/app.dart';
import 'package:claude_remote_control/controllers/app_controller.dart';
import 'package:claude_remote_control/models/models.dart';
import 'package:claude_remote_control/screens/permission_screen.dart';
import 'package:claude_remote_control/services/deep_links.dart';

import 'fakes.dart';

class FakeDeepLinkService implements DeepLinkService {
  final _controller = StreamController<Uri>.broadcast();
  Uri? initialLink;

  void emit(Uri uri) => _controller.add(uri);

  @override
  Future<Uri?> getInitialLink() async => initialLink;

  @override
  Stream<Uri> get links => _controller.stream;

  @override
  Future<void> dispose() async {
    if (!_controller.isClosed) await _controller.close();
  }
}

class TestEnv {
  TestEnv({
    required this.backend,
    required this.realtime,
    required this.credentials,
    required this.preferences,
    required this.controller,
  });

  final FakeBackend backend;
  final FakeRealtimeClient realtime;
  final MemoryCredentialStore credentials;
  final MemoryPreferencesStore preferences;
  final AppController controller;
}

Future<TestEnv> createReadyEnv({
  FakeBackend? backend,
  FakeRealtimeClient? realtime,
}) async {
  final FakeBackend resolvedBackend;
  if (backend != null) {
    resolvedBackend = backend;
  } else {
    resolvedBackend = FakeBackend()
      ..sessions = [
        makeSession(
          id: 'session-1',
          title: 'Fix parser',
          project: 'demo-project',
          lastPrompt: 'Run the parser tests',
          lastAssistant: '**All tests pass.**\n\n- parser ok',
        ),
      ];
  }
  final resolvedRealtime = realtime ?? FakeRealtimeClient();
  final credentials = MemoryCredentialStore();
  final preferences = MemoryPreferencesStore();
  final controller = AppController(
    credentials: credentials,
    preferences: preferences,
    realtimeFactory: () => resolvedRealtime,
    httpClientFactory: resolvedBackend.client,
    reconnectDelays: const [Duration(milliseconds: 10)],
    heartbeatInterval: const Duration(hours: 1),
    staleConnectionTimeout: const Duration(hours: 1),
  );
  await controller.init();
  await controller.pair(
    baseUrl: resolvedBackend.baseUrl,
    code: resolvedBackend.pairCode,
    deviceName: 'Pixel test',
  );
  for (var i = 0; i < 8; i++) {
    await Future<void>.value();
  }
  return TestEnv(
    backend: resolvedBackend,
    realtime: resolvedRealtime,
    credentials: credentials,
    preferences: preferences,
    controller: controller,
  );
}


Future<void> flush(WidgetTester tester, [int totalMs = 500]) async {
  const step = 25;
  for (var elapsed = 0; elapsed < totalMs; elapsed += step) {
    await tester.pump(const Duration(milliseconds: step));
  }
}

Future<void> pumpApp(
  WidgetTester tester,
  AppController controller, {
  DeepLinkService? deepLinks,
}) async {
  tester.view.physicalSize = const Size(430, 932);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
  await tester.pumpWidget(CrcApp(
    controller: controller,
    deepLinks: deepLinks ?? FakeDeepLinkService(),
  ));
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 50));
}


Future<void> scrollTo(WidgetTester tester, Finder target, Key listKey) async {
  await tester.dragUntilVisible(
    target,
    find.byKey(listKey),
    const Offset(0, -250),
  );
  await tester.pump();
}

Future<void> closeApp(WidgetTester tester, AppController controller) async {
  await tester.pumpWidget(const SizedBox());
  controller.dispose();
  await tester.pump();
}

void main() {
  testWidgets('pairing screen validates input and pairs a phone', (tester) async {
    final backend = FakeBackend()
      ..sessions = [
        makeSession(id: 'session-1', title: 'Fix parser', project: 'demo-project'),
      ];
    final realtime = FakeRealtimeClient();
    final credentials = MemoryCredentialStore();
    final preferences = MemoryPreferencesStore();
    final controller = AppController(
      credentials: credentials,
      preferences: preferences,
      realtimeFactory: () => realtime,
      httpClientFactory: backend.client,
      heartbeatInterval: const Duration(hours: 1),
      staleConnectionTimeout: const Duration(hours: 1),
    );
    await controller.init();
    await pumpApp(tester, controller);
    expect(find.byKey(const Key('pairing-url')), findsOneWidget);
    expect(find.text('Pair device'), findsOneWidget);

    await tester.tap(find.byKey(const Key('pairing-submit')));
    await tester.pump();
    expect(find.textContaining('Workstation URL is required'), findsOneWidget);

    await tester.enterText(find.byKey(const Key('pairing-url')), backend.baseUrl);
    await tester.enterText(find.byKey(const Key('pairing-code')), 'WRONG-CODE');
    await tester.tap(find.byKey(const Key('pairing-submit')));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 30));
    expect(find.textContaining('pairing code is invalid'), findsOneWidget);
    expect(controller.phase, AppPhase.needsPairing);

    await tester.enterText(find.byKey(const Key('pairing-code')), 'abcd-efgh');
    await tester.enterText(find.byKey(const Key('pairing-device')), 'Pixel 9');
    await tester.tap(find.byKey(const Key('pairing-submit')));
    await flush(tester);

    expect(find.text('Claude Remote Control'), findsOneWidget);
    expect(find.byKey(const Key('session-card-session-1')), findsOneWidget);
    expect(credentials.tokens[backend.baseUrl], 'paired-token');
    expect(backend.pairCalls, 2);
    await closeApp(tester, controller);
  });

  testWidgets('dashboard filters, opens session, sends prompt and keeps draft', (tester) async {
    final backend = FakeBackend()
      ..sessions = [
        makeSession(
          id: 'session-1',
          title: 'Running task',
          project: 'alpha-project',
          state: SessionState.running,
          lastPrompt: 'Run the parser tests',
          lastAssistant: '**All tests pass.**\n\n- parser ok',
        ),
        makeSession(
          id: 'session-2',
          title: 'Finished task',
          project: 'beta-project',
          state: SessionState.completed,
          lastPrompt: 'Done prompt',
          lastAssistant: 'All done',
          lastActivity: DateTime.now().subtract(const Duration(minutes: 3)),
        ),
      ];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);

    expect(find.text('alpha-project'), findsOneWidget);
    expect(find.text('beta-project'), findsOneWidget);

    await tester.ensureVisible(find.byKey(const Key('filter-completed')));
    await tester.pump();
    await tester.tap(find.byKey(const Key('filter-completed')));
    await tester.pump();
    expect(find.byKey(const Key('session-card-session-2')), findsOneWidget);
    expect(find.byKey(const Key('session-card-session-1')), findsNothing);

    await tester.tap(find.byKey(const Key('session-card-session-2')));
    await flush(tester);
    expect(find.text('Latest exchange'), findsOneWidget);
    expect(find.textContaining('All done'), findsWidgets);

    await tester.enterText(find.byKey(const Key('session-composer')), 'Follow up prompt');
    await tester.pump();
    expect(env.controller.draftFor('session-2'), 'Follow up prompt');
    await tester.tap(find.byKey(const Key('session-send')));
    await flush(tester);

    expect(backend.promptBodies.last['prompt'], 'Follow up prompt');
    expect(env.controller.draftFor('session-2'), isEmpty);
    expect(env.controller.promptsFor('session-2').first.prompt, 'Follow up prompt');
    await scrollTo(tester, find.text('QUEUED'), const Key('session-list'));
    expect(find.text('QUEUED'), findsOneWidget);
    await closeApp(tester, env.controller);
  });

  testWidgets('permission screen rejects with explanation and confirms high-risk approvals', (tester) async {
    final normal = makeInteraction(
      id: 'int-normal',
      summary: 'Bash: cargo test',
      toolInput: {'command': 'cargo test', 'description': 'Run tests'},
    );
    final risky = makeInteraction(
      id: 'int-risk',
      summary: 'Bash: rm -rf build',
      toolInput: {'command': 'rm -rf build', 'description': 'Clean build'},
    );
    final backend = FakeBackend()
      ..sessions = [makeSession()]
      ..interactions = [normal, risky];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);

    expect(find.byKey(const Key('dashboard-pending-card')), findsOneWidget);
    await tester.tap(find.text('Approvals'));
    await flush(tester);
    expect(find.byKey(const Key('approval-card-int-normal')), findsOneWidget);
    expect(find.byKey(const Key('approval-card-int-risk')), findsOneWidget);

    await tester.tap(find.byKey(const Key('review-int-normal')));
    await flush(tester);
    expect(find.text('Requested operation'), findsOneWidget);
    expect(find.text('cargo test'), findsWidgets);
    await tester.enterText(
      find.byKey(const Key('permission-reject-message')),
      'Not needed right now',
    );
    await tester.tap(find.byKey(const Key('permission-reject-btn')));
    await flush(tester);

    expect(backend.respondBodies.last['action'], 'reject');
    expect(backend.respondBodies.last['message'], 'Not needed right now');
    expect(backend.respondBodies.last['session_id'], 'session-1');
    expect(find.byKey(const Key('approval-card-int-normal')), findsNothing);

    // High-risk approval requires explicit confirmation.
    await tester.tap(find.byKey(const Key('review-int-risk')));
    await flush(tester);
    expect(find.text('HIGH-RISK COMMAND'), findsOneWidget);
    final callsBefore = backend.respondBodies.length;
    await tester.tap(find.byKey(const Key('permission-approve-btn')));
    await flush(tester);
    expect(find.text('Confirm high-risk action'), findsOneWidget);
    expect(backend.respondBodies.length, callsBefore);
    await tester.tap(find.byKey(const Key('high-risk-confirm')));
    await flush(tester);

    expect(backend.respondBodies.length, callsBefore + 1);
    expect(backend.respondBodies.last['action'], 'approve');
    expect(backend.respondBodies.last.containsKey('message'), isFalse);
    expect(env.controller.pendingInteractions, isEmpty);
    await closeApp(tester, env.controller);
  });

  testWidgets('permission screen disables actions while busy', (tester) async {
    final backend = FakeBackend()
      ..sessions = [makeSession()]
      ..interactions = [makeInteraction()]
      ..respondDelay = const Duration(milliseconds: 150);
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.text('Approvals'));
    await flush(tester);
    await tester.tap(find.byKey(const Key('review-interaction-1')));
    await flush(tester);

    await tester.tap(find.byKey(const Key('permission-approve-btn')));
    await tester.pump(const Duration(milliseconds: 20));
    final approveButton = tester.widget<FilledButton>(
      find.byKey(const Key('permission-approve-btn')),
    );
    expect(approveButton.onPressed, isNull);
    await flush(tester, 600);
    expect(backend.respondBodies, hasLength(1));
    expect(backend.respondBodies.single['action'], 'approve');
    await closeApp(tester, env.controller);
  });

  testWidgets('question form renders single, multi and free-text questions', (tester) async {
    final interaction = makeInteraction(
      id: 'question-1',
      kind: 'question',
      toolName: 'AskUserQuestion',
      summary: 'Ask user',
      toolInput: {
        'questions': [
          {
            'question': 'Which framework?',
            'header': 'Framework',
            'options': [
              {'label': 'React', 'description': 'Component library'},
              {'label': 'Vue', 'description': 'Progressive framework'},
            ],
            'multiSelect': false,
          },
          {
            'question': 'Pick features',
            'header': 'Features',
            'options': [
              {'label': 'Dark mode', 'description': ''},
              {'label': 'Offline', 'description': ''},
            ],
            'multiSelect': true,
          },
          {
            'question': 'Anything else?',
            'header': 'Notes',
            'options': [],
            'multiSelect': false,
          },
        ],
      },
    );
    tester.view.physicalSize = const Size(500, 1800);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(() {
      tester.view.resetPhysicalSize();
      tester.view.resetDevicePixelRatio();
    });
    Map<String, String>? submitted;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            padding: const EdgeInsets.all(16),
            child: QuestionForm(
              interaction: interaction,
              onSubmit: (answers) async {
                submitted = answers;
              },
            ),
          ),
        ),
      ),
    );
    expect(find.text('Which framework?'), findsOneWidget);
    expect(find.text('Pick features'), findsOneWidget);

    await tester.ensureVisible(find.byKey(const Key('question-submit')));
    await tester.tap(find.byKey(const Key('question-submit')));
    await tester.pump();
    expect(find.textContaining('answer every question'), findsOneWidget);

    await tester.ensureVisible(find.byKey(const Key('question-0-option-1')));
    await tester.tap(find.byKey(const Key('question-0-option-1')));
    await tester.ensureVisible(find.byKey(const Key('question-1-option-0')));
    await tester.tap(find.byKey(const Key('question-1-option-0')));
    await tester.ensureVisible(find.byKey(const Key('question-1-option-1')));
    await tester.tap(find.byKey(const Key('question-1-option-1')));
    await tester.ensureVisible(find.byKey(const Key('question-2-custom')));
    await tester.enterText(find.byKey(const Key('question-2-custom')), 'Ship it');
    await tester.pump();
    await tester.ensureVisible(find.byKey(const Key('question-submit')));
    await tester.tap(find.byKey(const Key('question-submit')));
    await flush(tester);

    expect(submitted, {
      'Which framework?': 'Vue',
      'Pick features': 'Dark mode, Offline',
      'Anything else?': 'Ship it',
    });

    // Custom answer overrides a selected option.
    await tester.ensureVisible(find.byKey(const Key('question-0-option-0')));
    await tester.tap(find.byKey(const Key('question-0-option-0')));
    await tester.ensureVisible(find.byKey(const Key('question-0-custom')));
    await tester.enterText(find.byKey(const Key('question-0-custom')), 'Svelte');
    await tester.pump();
    await tester.ensureVisible(find.byKey(const Key('question-submit')));
    await tester.tap(find.byKey(const Key('question-submit')));
    await flush(tester);
    expect(submitted!['Which framework?'], 'Svelte');
  });

  testWidgets('session retries failed prompts and confirms uncertain resend', (tester) async {
    final now = DateTime.now();
    final session = makeSession(id: 'session-1', title: 'Retry task');
    final failed = PromptRecord(
      id: 'prompt-failed',
      sessionId: 'session-1',
      clientRequestId: 'req-1',
      prompt: 'failed prompt text',
      status: PromptStatus.failed,
      createdAt: now,
      updatedAt: now,
      submittedAt: null,
      confirmedAt: null,
      claudePromptId: null,
      error: 'adapter failed',
      detail: null,
    );
    final uncertain = PromptRecord(
      id: 'prompt-uncertain',
      sessionId: 'session-1',
      clientRequestId: 'req-2',
      prompt: 'uncertain prompt text',
      status: PromptStatus.deliveryUncertain,
      createdAt: now.subtract(const Duration(seconds: 5)),
      updatedAt: now,
      submittedAt: null,
      confirmedAt: null,
      claudePromptId: null,
      error: null,
      detail: 'no confirmation',
    );
    final backend = FakeBackend()
      ..sessions = [session]
      ..prompts['session-1'] = [failed, uncertain]
      ..nextPromptStatus = PromptStatus.submitted;
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester);

    expect(find.text('FAILED'), findsOneWidget);
    expect(find.text('DELIVERY UNCERTAIN'), findsOneWidget);
    expect(find.textContaining('Delivery is uncertain'), findsOneWidget);

    await tester.ensureVisible(find.byKey(const Key('prompt-retry-prompt-failed')));
    await tester.tap(find.byKey(const Key('prompt-retry-prompt-failed')));
    await flush(tester);
    expect(find.text('Retry failed prompt?'), findsOneWidget);
    await tester.tap(find.byKey(const Key('retry-confirm')));
    await flush(tester);
    expect(backend.promptBodies, hasLength(1));
    expect(backend.promptBodies.single['prompt'], 'failed prompt text');

    await tester.ensureVisible(find.byKey(const Key('prompt-retry-prompt-uncertain')));
    await tester.tap(find.byKey(const Key('prompt-retry-prompt-uncertain')));
    await flush(tester);
    expect(find.text('Resend uncertain prompt?'), findsOneWidget);
    expect(find.textContaining('could duplicate'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await flush(tester);
    expect(backend.promptBodies, hasLength(1));
    await closeApp(tester, env.controller);
  });

  testWidgets('settings toggles theme, notifications and revokes devices', (tester) async {
    final backend = FakeBackend()
      ..sessions = [makeSession()]
      ..devices = [
        PublicDevice(
          id: 'device-1',
          name: 'Pixel test',
          createdAt: DateTime.fromMillisecondsSinceEpoch(1000),
          lastSeenAt: DateTime.now(),
        ),
        PublicDevice(
          id: 'device-2',
          name: 'Tablet',
          createdAt: DateTime.fromMillisecondsSinceEpoch(2000),
          lastSeenAt: DateTime.now(),
        ),
      ];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.text('Settings'));
    await flush(tester);

    expect(find.text('Connection diagnostics'), findsOneWidget);

    await scrollTo(tester, find.byKey(const Key('device-revoke-device-2')), const Key('settings-list'));
    expect(find.text('Tablet'), findsOneWidget);
    await tester.tap(find.byKey(const Key('device-revoke-device-2')));
    await flush(tester);
    expect(find.text('Revoke device?'), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, 'Revoke'));
    await flush(tester);
    expect(
      backend.requests.any((request) =>
          request.method == 'DELETE' && request.url.contains('/devices/device-2')),
      isTrue,
    );
    expect(find.text('Tablet'), findsNothing);

    await scrollTo(tester, find.text('Dark'), const Key('settings-list'));
    await tester.tap(find.text('Dark'));
    await tester.pump();
    expect(env.controller.themeMode, ThemeMode.dark);
    expect(tester.widget<MaterialApp>(find.byType(MaterialApp)).themeMode, ThemeMode.dark);

    final messenger = tester.state<ScaffoldMessengerState>(find.byType(ScaffoldMessenger));
    messenger.clearSnackBars();
    await tester.pump();
    await scrollTo(tester, find.byKey(const Key('notify-send-test')), const Key('settings-list'));
    expect(find.byKey(const Key('notify-provider-status')), findsOneWidget);
    await tester.tap(find.byKey(const Key('notify-send-test')));
    await flush(tester, 500);
    expect(backend.testNotificationCalls, 1);
    expect(find.text('Test notification sent'), findsOneWidget);

    await scrollTo(tester, find.byKey(const Key('notify-privacy-safe')), const Key('settings-list'));
    await tester.tap(find.byKey(const Key('notify-privacy-safe')));
    await tester.pump();
    expect(env.controller.notificationPreferences.privacySafeContent, isFalse);
    await closeApp(tester, env.controller);
  });

  testWidgets('connection loss banner shows while approvals and drafts remain', (tester) async {
    final backend = FakeBackend()
      ..sessions = [makeSession()]
      ..interactions = [makeInteraction()];
    final realtime = FakeRealtimeClient(autoConnect: false);
    final env = await createReadyEnv(backend: backend, realtime: realtime);
    await pumpApp(tester, env.controller);
    realtime.emitConnected();
    await tester.pump(const Duration(milliseconds: 20));
    env.controller.updateDraft('session-1', 'keep this draft');
    await tester.pump();
    realtime.emitDisconnected();
    await tester.pump(const Duration(milliseconds: 2));

    expect(env.controller.connectionPhase, ConnectionPhase.reconnecting);
    expect(find.textContaining('Connection lost'), findsOneWidget);
    expect(find.textContaining('Pending'), findsOneWidget);
    expect(env.controller.pendingInteractions, hasLength(1));
    expect(env.controller.draftFor('session-1'), 'keep this draft');
    await closeApp(tester, env.controller);
  });
  testWidgets('session notification sheet toggles per-session preferences', (tester) async {
    final backend = FakeBackend()..sessions = [makeSession(id: 'session-1', title: 'Mute me')];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester);
    await tester.tap(find.byKey(const Key('session-notifications-btn')));
    await flush(tester);
    expect(find.text('Notifications for this session'), findsOneWidget);

    await tester.tap(find.byKey(const Key('session-mute-switch')));
    await flush(tester);
    expect(backend.sessionNotificationPrefs['session-1']?['muted'], isTrue);
    expect(env.controller.sessionNotificationPrefsFor('session-1').muted, isTrue);

    await tester.tap(find.byKey(const Key('session-mute-switch')));
    await flush(tester);
    expect(backend.sessionNotificationPrefs['session-1']?['muted'], isFalse);
    await tester.tap(find.byKey(const Key('session-reminders-switch')));
    await flush(tester);
    expect(backend.sessionNotificationPrefs['session-1']?['reminders_enabled'], isFalse);
    await closeApp(tester, env.controller);
  });

  testWidgets('deep link opens session and pending permission screen', (tester) async {
    final backend = FakeBackend()
      ..sessions = [makeSession(id: 'session-1', title: 'Deep linked task')]
      ..interactions = [makeInteraction(id: 'interaction-1', sessionId: 'session-1')];
    final env = await createReadyEnv(backend: backend);
    final links = FakeDeepLinkService();
    await pumpApp(tester, env.controller, deepLinks: links);
    links.emit(
      Uri.parse('claude-remote-control://session/session-1?interaction=interaction-1'),
    );
    await tester.pump();
    await flush(tester, 700);
    await flush(tester, 300);
    expect(find.text('Permission request'), findsOneWidget);
    expect(find.text('cargo test'), findsWidgets);
    tester.state<NavigatorState>(find.byType(Navigator).first).pop();
    await flush(tester);
    expect(find.text('Latest exchange'), findsOneWidget);
    await closeApp(tester, env.controller);
  });

}
