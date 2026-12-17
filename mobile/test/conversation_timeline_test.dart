import 'package:flutter_test/flutter_test.dart';

import 'package:claude_remote_control/models/models.dart';
import 'package:claude_remote_control/utils/conversation_merge.dart';
import 'package:claude_remote_control/utils/conversation_timeline.dart';

import 'fakes.dart';

void main() {
  List<ConversationItem> sampleItems() {
    final base = DateTime(2026, 12, 17, 10, 0, 0).millisecondsSinceEpoch;
    return [
      makeUserMessage('user:u1', 'Check the repo', tsMs: base),
      makeAssistantMessage(
        'assistant:m1',
        const [
          ConversationBlock(type: 'thinking', text: 'Plan the checks'),
          ConversationBlock(type: 'text', text: 'Checking now'),
          ConversationBlock(
            type: 'tool_use',
            id: 'call_1',
            name: 'Bash',
            input: {'command': 'echo ok'},
          ),
        ],
        messageId: 'm1',
        tsMs: base + 1000,
      ),
      makeToolResult('tool_result:tr1', 'call_1', 'ok', tsMs: base + 1500),
      makeAssistantMessage(
        'assistant:m2',
        const [
          ConversationBlock(type: 'thinking', text: 'Second thought'),
          ConversationBlock(
            type: 'tool_use',
            id: 'call_2',
            name: 'Read',
            input: {'file_path': 'a.txt'},
          ),
        ],
        messageId: 'm2',
        tsMs: base + 2000,
      ),
      makeToolResult('tool_result:tr2', 'call_2', 'content', tsMs: base + 2500),
      makeAssistantMessage(
        'assistant:m3',
        const [ConversationBlock(type: 'text', text: 'All done')],
        messageId: 'm3',
        tsMs: base + 3000,
      ),
    ];
  }

  Map<String, ConversationItem> resultMap(List<ConversationItem> items) => {
        for (final item in items)
          if (item.isToolResult && item.toolUseId != null)
            item.toolUseId!: item,
      };

  test('groups thinking and sequenced tools into one expandable activity node', () {
    final items = sampleItems();
    final entries = buildConversationEntries(items: items, prompts: const []);
    final nodes = buildConversationNodes(
      entries: entries,
      toolResults: resultMap(items),
      groupActivity: true,
    );

    expect(nodes, hasLength(4));
    expect(nodes[0], isA<ConversationUserNode>());
    final activity = nodes[1] as ConversationActivityNode;
    expect(activity.parts, hasLength(4));
    expect(activity.parts[0], isA<ConversationThinkingPart>());
    final tool1 = activity.parts[1] as ConversationToolPart;
    expect(tool1.block.id, 'call_1');
    expect(tool1.result?.content, 'ok');
    expect(activity.parts[2], isA<ConversationThinkingPart>());
    final tool2 = activity.parts[3] as ConversationToolPart;
    expect(tool2.block.id, 'call_2');
    expect(tool2.result?.content, 'content');
    expect((nodes[2] as ConversationTextNode).text, 'Checking now');
    expect((nodes[3] as ConversationTextNode).text, 'All done');
  });

  test('keeps special question/plan tools outside the activity bundle', () {
    final base = DateTime(2026, 12, 17, 10, 0, 0).millisecondsSinceEpoch;
    final items = [
      makeUserMessage('user:u1', 'Ask me', tsMs: base),
      makeAssistantMessage(
        'assistant:m1',
        const [
          ConversationBlock(type: 'thinking', text: 'Need input'),
          ConversationBlock(
            type: 'tool_use',
            id: 'call_bash',
            name: 'Bash',
            input: {'command': 'echo hi'},
          ),
          ConversationBlock(
            type: 'tool_use',
            id: 'call_q',
            name: 'AskUserQuestion',
            input: {
              'questions': [
                {'question': 'Q?', 'header': 'H', 'options': [], 'multiSelect': false},
              ],
            },
          ),
          ConversationBlock(type: 'text', text: 'After question'),
        ],
        messageId: 'm1',
        tsMs: base + 1000,
      ),
    ];
    final entries = buildConversationEntries(items: items, prompts: const []);
    final nodes = buildConversationNodes(
      entries: entries,
      toolResults: const {},
      groupActivity: true,
    );
    expect(nodes.map((node) => node.runtimeType).toList(), [
      ConversationUserNode,
      ConversationActivityNode,
      ConversationToolNode,
      ConversationTextNode,
    ]);
    final activity = nodes[1] as ConversationActivityNode;
    expect(activity.parts, hasLength(2));
    expect((nodes[2] as ConversationToolNode).block.id, 'call_q');
  });

  test('disabled grouping keeps chronological individual thinking and tool nodes', () {
    final items = sampleItems();
    final entries = buildConversationEntries(items: items, prompts: const []);
    final nodes = buildConversationNodes(
      entries: entries,
      toolResults: resultMap(items),
      groupActivity: false,
    );
    expect(nodes.map((node) => node.runtimeType).toList(), [
      ConversationUserNode,
      ConversationThinkingNode,
      ConversationTextNode,
      ConversationToolNode,
      ConversationThinkingNode,
      ConversationToolNode,
      ConversationTextNode,
    ]);
    expect((nodes[3] as ConversationToolNode).result?.content, 'ok');
    expect((nodes[6] as ConversationTextNode).text, 'All done');
  });

  test('assistant images and documents become standalone media nodes', () {
    final items = [
      makeAssistantMessage(
        'assistant:m1',
        const [
          ConversationBlock(type: 'thinking', text: 'Inspect'),
          ConversationBlock(
            type: 'tool_use',
            id: 'call_1',
            name: 'Read',
            input: {'file_path': 'a.png'},
          ),
          ConversationBlock(
            type: 'image',
            mediaType: 'image/png',
            mediaId: 'img-1',
            byteSize: 10,
          ),
          ConversationBlock(
            type: 'document',
            mediaId: 'doc-1',
            name: 'notes.txt',
            mediaType: 'text/plain; charset=utf-8',
            byteSize: 20,
          ),
        ],
        messageId: 'm1',
      ),
    ];
    final entries = buildConversationEntries(items: items, prompts: const []);
    final nodes = buildConversationNodes(
      entries: entries,
      toolResults: resultMap(items),
      groupActivity: true,
    );
    expect(nodes.map((node) => node.runtimeType).toList(), [
      ConversationActivityNode,
      ConversationMediaNode,
      ConversationMediaNode,
    ]);
    final image = nodes[1] as ConversationMediaNode;
    expect(image.id, 'image:img-1:2');
    expect(image.block.type, 'image');
    expect(image.block.mediaId, 'img-1');
    final document = nodes[2] as ConversationMediaNode;
    expect(document.id, 'document:doc-1:3');
    expect(document.block.name, 'notes.txt');
  });

  test('orphan tool result becomes an activity part when grouped', () {
    final items = [
      makeAssistantMessage(
        'assistant:m1',
        const [
          ConversationBlock(type: 'tool_use', id: 'call_1', name: 'Read', input: {}),
        ],
        messageId: 'm1',
      ),
      makeToolResult('tool_result:tr1', 'call_1', 'attached'),
      makeToolResult('tool_result:orphan', 'missing', 'orphan output'),
    ];
    final entries = buildConversationEntries(items: items, prompts: const []);
    final nodes = buildConversationNodes(
      entries: entries,
      toolResults: resultMap(items),
      groupActivity: true,
    );
    final activity = nodes.single as ConversationActivityNode;
    expect(activity.parts, hasLength(2));
    expect(activity.parts[0], isA<ConversationToolPart>());
    expect(activity.parts[1], isA<ConversationToolResultPart>());
    expect((activity.parts[1] as ConversationToolResultPart).result.content, 'orphan output');
  });
}
