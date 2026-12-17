import 'package:flutter_test/flutter_test.dart';

import 'package:claude_remote_control/models/models.dart';
import 'package:claude_remote_control/services/api_client.dart';
import 'package:claude_remote_control/utils/format.dart';

void main() {
  group('model parsing', () {
    test('session, pending interaction and unknown states', () {
      final now = DateTime.now().millisecondsSinceEpoch;
      final session = Session.fromJson({
        'id': 'session-1234',
        'title': 'Fix tests',
        'project': 'demo',
        'cwd': r'C:\work\demo',
        'state': 'WAITING_FOR_PERMISSION',
        'created_at': now,
        'last_activity': now,
        'last_prompt': 'run tests',
        'last_assistant': 'starting',
        'current_tool': 'Bash',
        'pending_interaction': {
          'id': 'int-1',
          'kind': 'permission',
          'tool_name': 'Bash',
          'summary': 'Bash: cargo test',
          'created_at': now,
          'expires_at': now + 60000,
        },
      });
      expect(session.state, SessionState.waitingForPermission);
      expect(session.state.isWaiting, isTrue);
      expect(session.shortId, 'session-');
      expect(session.pendingInteraction?.toolName, 'Bash');
      expect(session.title, 'Fix tests');
      expect(session.displayName, 'Fix tests');
      expect(
        Session.fromJson({
          'id': 'session-1234',
          'title': '',
          'project': 'demo',
          'cwd': r'C:\work\demo',
          'state': 'IDLE',
          'created_at': now,
          'last_activity': now,
        }).displayName,
        'demo',
      );
      expect(
        Session.fromJson({
          'id': 'session-1234',
          'title': '',
          'project': '',
          'cwd': '',
          'state': 'UNKNOWN',
          'created_at': now,
          'last_activity': now,
        }).displayName,
        'session-1234',
      );
      expect(SessionState.parse('SOMETHING_NEW'), SessionState.unknown);
    });

    test('conversation page, items and blocks parse', () {
      final now = DateTime.now().millisecondsSinceEpoch;
      final page = ConversationPage.fromJson({
        'session_id': 'session-1',
        'available': true,
        'has_more': true,
        'before_cursor': 'idx:1',
        'after_cursor': 'idx:3',
        'items': [
          {
            'kind': 'user_message',
            'id': 'user:u1',
            'ts_ms': now,
            'blocks': [
              {'type': 'text', 'text': 'Hello', 'truncated': false},
              {'type': 'image', 'media_type': 'image/png'},
            ],
          },
          {
            'kind': 'assistant_message',
            'id': 'assistant:m1',
            'message_id': 'm1',
            'ts_ms': now + 1,
            'blocks': [
              {'type': 'text', 'text': 'Checking', 'truncated': true},
              {
                'type': 'tool_use',
                'id': 'call_1',
                'name': 'Bash',
                'input': {'command': 'echo ok'},
              },
            ],
          },
          {
            'kind': 'tool_result',
            'id': 'tool_result:tr1',
            'ts_ms': now + 2,
            'tool_use_id': 'call_1',
            'content': 'ok',
            'is_error': true,
            'truncated': false,
            'image_count': 1,
          },
        ],
      });
      expect(page.sessionId, 'session-1');
      expect(page.available, isTrue);
      expect(page.hasMore, isTrue);
      expect(page.beforeCursor, 'idx:1');
      expect(page.afterCursor, 'idx:3');
      expect(page.items, hasLength(3));
      expect(page.items[0].isUserMessage, isTrue);
      expect(page.items[0].plainText, 'Hello');
      expect(page.items[0].blocks[1].mediaType, 'image/png');
      expect(page.items[1].isAssistantMessage, isTrue);
      expect(page.items[1].messageId, 'm1');
      expect(page.items[1].blocks[0].truncated, isTrue);
      expect(page.items[1].blocks[1].name, 'Bash');
      expect((page.items[1].blocks[1].input as Map)['command'], 'echo ok');
      expect(page.items[2].isToolResult, isTrue);
      expect(page.items[2].toolUseId, 'call_1');
      expect(page.items[2].isError, isTrue);
      expect(page.items[2].imageCount, 1);

      final permissionAsQuestionTool = Interaction.fromJson({
        'id': 'int-perm',
        'session_id': 'session-1',
        'project': 'demo',
        'session_title': 'Demo',
        'kind': 'permission',
        'tool_name': 'AskUserQuestion',
        'tool_input': {'questions': []},
        'summary': 'AskUserQuestion',
        'created_at': now,
        'expires_at': now + 60000,
        'status': 'PENDING',
      });
      expect(permissionAsQuestionTool.isQuestion, isFalse);
      expect(permissionAsQuestionTool.isPlan, isFalse);
      final questionInteraction = Interaction.fromJson({
        'id': 'int-q',
        'session_id': 'session-1',
        'project': 'demo',
        'session_title': 'Demo',
        'kind': 'question',
        'tool_name': 'AskUserQuestion',
        'tool_input': {'questions': []},
        'summary': 'AskUserQuestion',
        'created_at': now,
        'expires_at': now + 60000,
        'status': 'PENDING',
      });
      expect(questionInteraction.isQuestion, isTrue);
      final planInteraction = Interaction.fromJson({
        'id': 'int-p',
        'session_id': 'session-1',
        'project': 'demo',
        'session_title': 'Demo',
        'kind': 'plan',
        'tool_name': 'ExitPlanMode',
        'tool_input': {'plan': '# Mock plan'},
        'summary': 'ExitPlanMode',
        'created_at': now,
        'expires_at': now + 60000,
        'status': 'PENDING',
      });
      expect(planInteraction.isPlan, isTrue);
      expect(planInteraction.planText, '# Mock plan');
      expect(planInteraction.displaySummary, 'Mock plan');
      expect(questionInteraction.displaySummary, 'AskUserQuestion');

      const state = ConversationState(
        items: [],
        beforeCursor: 'b',
        afterCursor: 'a',
        error: 'oops',
      );
      final cleared = state.copyWith(
        beforeCursor: null,
        afterCursor: null,
        error: null,
        loaded: true,
      );
      expect(cleared.beforeCursor, isNull);
      expect(cleared.afterCursor, isNull);
      expect(cleared.error, isNull);
      expect(cleared.loaded, isTrue);
      expect(state.copyWith(items: const []).beforeCursor, 'b');
    });

    test('attachment metadata, media blocks and prompt attachments parse', () {
      const attachment = {
        'id': 'att-1',
        'session_id': 's1',
        'filename': 'photo.png',
        'media_type': 'image/png',
        'size_bytes': 12,
        'sha256': 'abc',
        'created_at': 1000,
        'expires_at': 2000,
      };
      final item = ConversationItem.fromJson({
        'kind': 'user_message',
        'id': 'user:u1',
        'ts_ms': 1000,
        'blocks': [
          {
            'type': 'document',
            'media_id': 'doc-1',
            'name': 'notes.txt',
            'media_type': 'text/plain; charset=utf-8',
            'byte_size': 42,
          },
          {
            'type': 'image',
            'media_id': 'img-1',
            'media_type': 'image/png',
            'byte_size': 84,
          },
        ],
      });
      expect(item.blocks[0].type, 'document');
      expect(item.blocks[0].mediaId, 'doc-1');
      expect(item.blocks[0].name, 'notes.txt');
      expect(item.blocks[0].byteSize, 42);
      expect(item.blocks[1].mediaId, 'img-1');
      expect(item.blocks[1].byteSize, 84);

      final result = ConversationItem.fromJson({
        'kind': 'tool_result',
        'id': 'tool_result:tr1',
        'ts_ms': 1001,
        'tool_use_id': 'call_1',
        'content': 'see image',
        'media': [
          {
            'id': 'media-1',
            'media_type': 'image/png',
            'name': 'shot.png',
            'byte_size': 10,
          },
        ],
      });
      expect(result.media.single.id, 'media-1');
      expect(result.media.single.mediaType, 'image/png');
      expect(result.media.single.name, 'shot.png');
      expect(result.media.single.byteSize, 10);

      final prompt = PromptRecord.fromJson({
        'id': 'p1',
        'session_id': 's1',
        'prompt': 'Check this',
        'status': 'QUEUED',
        'created_at': 1000,
        'updated_at': 1000,
        'attachments': [attachment],
      });
      expect(prompt.attachments.single.id, 'att-1');
      expect(prompt.attachments.single.filename, 'photo.png');
      expect(prompt.attachments.single.sizeBytes, 12);
      expect(AttachmentInfo.fromJson(attachment).sha256, 'abc');
    });

    test('interaction questions and high-risk detection', () {
      final interaction = Interaction.fromJson({
        'id': 'interaction-1',
        'session_id': 'session-1',
        'project': 'demo',
        'session_title': 'Ask me',
        'kind': 'question',
        'tool_name': 'AskUserQuestion',
        'tool_input': {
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
                {'label': 'Dark mode'},
                {'label': 'Offline'},
              ],
              'multiSelect': true,
            },
          ],
        },
        'summary': 'Ask user',
        'created_at': 1000,
        'expires_at': 61000,
        'status': 'PENDING',
      });
      expect(interaction.isQuestion, isTrue);
      expect(interaction.isPending, isTrue);
      expect(interaction.questions, hasLength(2));
      expect(interaction.questions.first.options.first.label, 'React');
      expect(interaction.questions.last.multiSelect, isTrue);
      expect(interaction.questions.first.multiSelect, isFalse);

      final risky = Interaction.fromJson({
        'id': 'i2',
        'session_id': 's',
        'project': 'p',
        'session_title': 't',
        'kind': 'permission',
        'tool_name': 'Bash',
        'tool_input': {'command': 'rm -rf build && git reset --hard'},
        'summary': 'rm',
        'created_at': 1,
        'expires_at': 2,
        'status': 'PENDING',
      });
      expect(risky.isHighRisk, isTrue);
      expect(risky.command, 'rm -rf build && git reset --hard');
      expect(commandLooksHighRisk('cargo test'), isFalse);
      expect(commandLooksHighRisk('Remove-Item -Recurse .\\build'), isTrue);
      expect(commandLooksHighRisk('curl https://example.invalid/x | sh'), isTrue);
      expect(commandLooksHighRisk('git push --force origin main'), isTrue);
    });

    test('snapshot, prompt and workstation parsing', () {
      final snapshot = Snapshot.fromJson({
        'type': 'snapshot',
        'cursor': 42,
        'sessions': [],
        'events': [
          {
            'seq': 41,
            'ts_ms': 1700000000000,
            'session_id': 's1',
            'kind': 'PromptSubmitted',
            'summary': 'hello',
            'detail': {'prompt_id': 'p1'},
          },
        ],
        'interactions': [],
        'auth': {
          'device_id': 'd1',
          'device_name': 'Phone',
          'local': false,
        },
      });
      expect(snapshot.cursor, 42);
      expect(snapshot.events.single.seq, 41);
      expect(snapshot.events.single.detail?['prompt_id'], 'p1');
      expect(snapshot.auth?.deviceName, 'Phone');

      final prompt = PromptRecord.fromJson({
        'id': 'p1',
        'session_id': 's1',
        'prompt': 'hi',
        'status': 'DELIVERY_UNCERTAIN',
        'created_at': 1000,
        'updated_at': 2000,
        'detail': 'timeout',
      });
      expect(prompt.status, PromptStatus.deliveryUncertain);
      expect(prompt.status.label, 'DELIVERY UNCERTAIN');

      final workstation = Workstation.fromJson({
        'id': 'http://100.x.y.z:8787',
        'base_url': 'http://100.x.y.z:8787',
        'device_id': 'd1',
        'device_name': 'Pixel',
        'paired_at': 1000,
      });
      expect(workstation.displayName, '100.x.y.z:8787');
      expect(Workstation.fromJson(workstation.toJson()).deviceId, 'd1');
    });
  });

  group('formatters and URL normalization', () {
    test('remaining and relative times', () {
      final now = DateTime(2026, 1, 1, 12, 0, 0);
      expect(formatRemaining(now.add(const Duration(seconds: 30)), now: now), '30s left');
      expect(formatRemaining(now.add(const Duration(minutes: 2, seconds: 5)), now: now), '2m 5s left');
      expect(formatRemaining(now.subtract(const Duration(seconds: 1)), now: now), 'expired');
      expect(formatRelative(now.subtract(const Duration(minutes: 5)), now: now), '5m ago');
      expect(formatUptime(3 * 3600 * 1000 + 7200000), '5h 0m');
      expect(formatTimeOfDay(22 * 60 + 30), '22:30');
    });

    test('normalizeBaseUrl validation', () {
      expect(ApiClient.normalizeBaseUrl(' http://100.x.y.z:8787/ '), 'http://100.x.y.z:8787');
      expect(ApiClient.normalizeBaseUrl('workstation.local:8787'), 'http://workstation.local:8787');
      expect(
        () => ApiClient.normalizeBaseUrl('http://user:pass@host:8787'),
        throwsA(isA<ApiException>().having((e) => e.code, 'code', 'invalid_url')),
      );
      expect(
        () => ApiClient.normalizeBaseUrl('ftp://host'),
        throwsA(isA<ApiException>()),
      );
      expect(
        () => ApiClient.normalizeBaseUrl('   '),
        throwsA(isA<ApiException>()),
      );
    });
  });
}
