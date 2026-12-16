import 'package:flutter_test/flutter_test.dart';
import 'package:http/testing.dart';

import 'package:claude_remote_control/models/models.dart';
import 'package:claude_remote_control/services/api_client.dart';

import 'fakes.dart';

void main() {
  late FakeBackend backend;
  late ApiClient api;

  setUp(() {
    backend = FakeBackend();
    backend.validToken = 'test-token';
    backend.sessions = [makeSession()];
    backend.devices = [
      PublicDevice(
        id: 'device-1',
        name: 'Pixel test',
        createdAt: DateTime.fromMillisecondsSinceEpoch(1000),
        lastSeenAt: DateTime.fromMillisecondsSinceEpoch(2000),
      ),
    ];
    api = ApiClient(
      baseUrl: backend.baseUrl,
      token: 'test-token',
      httpClient: backend.client(),
    );
  });

  tearDown(() => api.close());

  test('health and auth status parse', () async {
    final health = await api.health();
    expect(health.status, 'ok');
    expect(health.database, 'ok');
    expect(health.uptimeMs, 12345);
    final auth = await api.authStatus();
    expect(auth.authenticated, isTrue);
    expect(auth.deviceName, 'Pixel test');
  });

  test('pairing flow and errors', () async {
    final pairing = ApiClient(baseUrl: backend.baseUrl, httpClient: backend.client());
    addTearDown(pairing.close);
    final result = await pairing.pairComplete(code: 'ABCD-EFGH', deviceName: 'New phone');
    expect(result.token, 'paired-token');
    expect(result.deviceId, 'device-1');
    expect(result.deviceName, 'New phone');
    expect(backend.pairCalls, 1);

    await expectLater(
      pairing.pairComplete(code: 'WRONG-CODE', deviceName: 'New phone'),
      throwsA(isA<ApiException>()
          .having((e) => e.statusCode, 'status', 400)
          .having((e) => e.code, 'code', 'invalid_or_expired_code')),
    );
  });

  test('protected endpoints reject missing token', () async {
    final anonymous = ApiClient(baseUrl: backend.baseUrl, httpClient: backend.client());
    addTearDown(anonymous.close);
    await expectLater(
      anonymous.getSessions(),
      throwsA(isA<ApiException>()
          .having((e) => e.isUnauthorized, 'unauthorized', isTrue)),
    );
    await expectLater(
      anonymous.authStatus(),
      throwsA(isA<ApiException>()
          .having((e) => e.isUnauthorized, 'unauthorized', isTrue)),
    );
  });

  test('sessions, interactions and responses serialize correctly', () async {
    final sessions = await api.getSessions();
    expect(sessions, hasLength(1));
    expect(sessions.first.state, SessionState.running);
    expect(backend.requests.last.headers['authorization'], 'Bearer test-token');

    backend.interactions = [makeInteraction()];
    final pending = await api.getInteractions(status: 'pending');
    expect(pending.single.id, 'interaction-1');

    final approved = await api.respondInteraction(
      interactionId: 'interaction-1',
      sessionId: 'session-1',
      action: 'approve',
    );
    expect(approved.status, InteractionStatus.approved);
    expect(backend.respondBodies.last.containsKey('message'), isFalse);

    backend.interactions = [makeInteraction(id: 'interaction-2')];
    final rejected = await api.respondInteraction(
      interactionId: 'interaction-2',
      sessionId: 'session-1',
      action: 'reject',
      message: '  not needed  ',
    );
    expect(rejected.status, InteractionStatus.rejected);
    expect(backend.respondBodies.last['message'], 'not needed');
    expect(rejected.decisionMessage, 'not needed');
  });

  test('prompt submission, idempotent retry and errors', () async {
    backend.nextPromptStatus = PromptStatus.submitted;
    final first = await api.submitPrompt(
      sessionId: 'session-1',
      prompt: 'Hello',
      clientRequestId: 'req-1',
    );
    expect(first.deduplicated, isFalse);
    expect(first.prompt.status, PromptStatus.submitted);
    expect(backend.promptBodies.last['client_request_id'], 'req-1');

    final retry = await api.submitPrompt(
      sessionId: 'session-1',
      prompt: 'Hello',
      clientRequestId: 'req-1',
    );
    expect(retry.deduplicated, isTrue);
    expect(retry.prompt.id, first.prompt.id);
    expect(backend.promptBodies, hasLength(2));

    final prompts = await api.getPrompts('session-1');
    expect(prompts.single.prompt, 'Hello');

    await expectLater(
      api.submitPrompt(sessionId: 'session-1', prompt: '  ', clientRequestId: 'req-2'),
      throwsA(isA<ApiException>().having((e) => e.statusCode, 'status', 400)),
    );
    await expectLater(
      api.getPrompt('missing'),
      throwsA(isA<ApiException>().having((e) => e.statusCode, 'status', 404)),
    );
  });

  test('devices and audit endpoints', () async {
    final devices = await api.getDevices();
    expect(devices.single.name, 'Pixel test');
    await api.revokeDevice('device-1');
    expect((await api.getDevices()), isEmpty);
    expect(await api.getAudit(limit: 10), isEmpty);
  });

  test('network failures and invalid JSON map to ApiException', () async {
    backend.networkDown = true;
    await expectLater(
      api.getSessions(),
      throwsA(isA<ApiException>()
          .having((e) => e.isNetwork, 'network', isTrue)
          .having((e) => e.code, 'code', 'network')),
    );

    final garbage = ApiClient(
      baseUrl: 'http://garbage.test:8787',
      token: 't',
      httpClient: MockClient((request) async => throw Exception('boom')),
    );
    addTearDown(garbage.close);
    await expectLater(
      garbage.getSessions(),
      throwsA(isA<ApiException>().having((e) => e.isNetwork, 'network', isTrue)),
    );
  });
}
