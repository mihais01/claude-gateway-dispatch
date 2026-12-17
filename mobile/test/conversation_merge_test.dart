import 'package:flutter_test/flutter_test.dart';

import 'package:claude_remote_control/models/models.dart';
import 'package:claude_remote_control/utils/conversation_merge.dart';

import 'fakes.dart';

PromptRecord _prompt(
  String id,
  String text,
  DateTime createdAt, {
  PromptStatus status = PromptStatus.confirmed,
}) {
  return PromptRecord(
    id: id,
    sessionId: 'session-1',
    clientRequestId: null,
    prompt: text,
    status: status,
    createdAt: createdAt,
    updatedAt: createdAt,
    submittedAt: null,
    confirmedAt: null,
    claudePromptId: null,
    error: null,
    detail: null,
  );
}

void main() {
  test('matches transcript user message with prompt record once', () {
    final created = DateTime(2026, 12, 17, 10, 0, 0);
    final entries = buildConversationEntries(
      sessionId: 'session-1',
      prompts: [_prompt('p1', 'Hello Claude', created)],
      items: [
        makeUserMessage(
          'user:u1',
          '  Hello Claude  ',
          tsMs: created.add(const Duration(seconds: 2)).millisecondsSinceEpoch,
        ),
        makeAssistantMessage(
          'assistant:m1',
          const [ConversationBlock(type: 'text', text: 'Hi')],
          tsMs: created.add(const Duration(seconds: 3)).millisecondsSinceEpoch,
        ),
      ],
    );
    expect(entries, hasLength(2));
    expect(entries[0].optimistic, isFalse);
    expect(entries[0].prompt?.id, 'p1');
    expect(entries[1].prompt, isNull);
  });

  test('unmatched prompt records become optimistic bubbles without duplicates', () {
    final created = DateTime(2026, 12, 17, 10, 0, 0);
    final entries = buildConversationEntries(
      sessionId: 'session-1',
      prompts: [
        _prompt('p1', 'Repeat', created, status: PromptStatus.failed),
        _prompt('p2', 'Repeat', created.add(const Duration(seconds: 1))),
      ],
      items: [
        makeUserMessage(
          'user:u1',
          'Repeat',
          tsMs: created.add(const Duration(seconds: 2)).millisecondsSinceEpoch,
        ),
      ],
    );
    expect(entries, hasLength(2));
    expect(entries[0].prompt?.id, 'p1');
    expect(entries[0].optimistic, isTrue);
    expect(entries[0].item.id, 'prompt:p1');
    expect(entries[1].prompt?.id, 'p2');
    expect(entries[1].optimistic, isFalse);
    expect(entries[1].item.id, 'user:u1');
  });

  test('matched tool results attach to tool use and orphan results remain', () {
    final entries = buildConversationEntries(
      prompts: const [],
      items: [
        makeAssistantMessage(
          'assistant:m1',
          const [
            ConversationBlock(
              type: 'tool_use',
              id: 'call_1',
              name: 'Bash',
              input: {'command': 'echo ok'},
            ),
          ],
        ),
        makeToolResult('tool_result:tr1', 'call_1', 'ok'),
        makeToolResult('tool_result:orphan', 'missing', 'orphan output'),
      ],
    );
    expect(entries, hasLength(2));
    expect(entries[0].item.id, 'assistant:m1');
    expect(entries[1].item.id, 'tool_result:orphan');
  });

  test('old prompts outside time window are not matched', () {
    final created = DateTime(2026, 12, 17, 10, 0, 0);
    final entries = buildConversationEntries(
      sessionId: 'session-1',
      prompts: [_prompt('p1', 'Hello', created)],
      items: [
        makeUserMessage(
          'user:u1',
          'Hello',
          tsMs: created.add(const Duration(minutes: 30)).millisecondsSinceEpoch,
        ),
      ],
    );
    expect(entries, hasLength(2));
    expect(entries.every((entry) => entry.optimistic == false), isFalse);
  });

  test('matches attachment prompt when Desktop normalizes whitespace', () {
    final created = DateTime(2026, 12, 17, 10, 0, 0);
    const manifest =
        'Please inspect the attached file(s).\n\nAttached files (local workstation paths):\n'
        '- photo.png (image/png, 12 bytes): C:\\work\\uploads\\id-1\n';
    final transcriptText = manifest
        .replaceAll('\n', '\r\n')
        .split(RegExp(r'\s+'))
        .where((part) => part.isNotEmpty)
        .join('  ');
    final entries = buildConversationEntries(
      sessionId: 'session-1',
      prompts: [_prompt('p-attach', manifest, created)],
      items: [
        makeUserMessage(
          'user:u1',
          transcriptText,
          tsMs: created.add(const Duration(seconds: 2)).millisecondsSinceEpoch,
        ),
      ],
    );
    expect(entries, hasLength(1));
    expect(entries.single.optimistic, isFalse);
    expect(entries.single.prompt?.id, 'p-attach');
  });
}
