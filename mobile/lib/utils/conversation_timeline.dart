import '../models/models.dart';
import 'conversation_merge.dart';

sealed class ConversationNode {
  const ConversationNode();
  String get id;
}

class ConversationUserNode extends ConversationNode {
  const ConversationUserNode(this.entry);

  final ConversationEntry entry;

  @override
  String get id => 'user:${entry.item.id}';
}

class ConversationTextNode extends ConversationNode {
  const ConversationTextNode({
    required this.id,
    required this.text,
    required this.truncated,
  });

  @override
  final String id;
  final String text;
  final bool truncated;
}

class ConversationThinkingNode extends ConversationNode {
  const ConversationThinkingNode({
    required this.id,
    required this.text,
    required this.truncated,
  });

  @override
  final String id;
  final String text;
  final bool truncated;
}

class ConversationToolNode extends ConversationNode {
  const ConversationToolNode({required this.block, required this.result});

  final ConversationBlock block;
  final ConversationItem? result;

  @override
  String get id => block.id.isNotEmpty ? block.id : block.name;
}

class ConversationToolResultNode extends ConversationNode {
  const ConversationToolResultNode(this.result);

  final ConversationItem result;

  @override
  String get id => result.id;
}

class ConversationMediaNode extends ConversationNode {
  const ConversationMediaNode({required this.id, required this.block});

  @override
  final String id;
  final ConversationBlock block;
}

sealed class ConversationActivityPart {
  const ConversationActivityPart();
  String get id;
}

class ConversationThinkingPart extends ConversationActivityPart {
  const ConversationThinkingPart({
    required this.id,
    required this.text,
    required this.truncated,
  });

  @override
  final String id;
  final String text;
  final bool truncated;
}

class ConversationToolPart extends ConversationActivityPart {
  const ConversationToolPart({required this.block, required this.result});

  final ConversationBlock block;
  final ConversationItem? result;

  @override
  String get id => block.id.isNotEmpty ? block.id : block.name;
}

class ConversationToolResultPart extends ConversationActivityPart {
  const ConversationToolResultPart(this.result);

  final ConversationItem result;

  @override
  String get id => result.id;
}

class ConversationActivityNode extends ConversationNode {
  const ConversationActivityNode({required this.parts});

  final List<ConversationActivityPart> parts;

  @override
  String get id => parts.isEmpty ? 'activity:empty' : parts.first.id;
}

List<ConversationNode> buildConversationNodes({
  required List<ConversationEntry> entries,
  required Map<String, ConversationItem> toolResults,
  required bool groupActivity,
}) {
  final nodes = <ConversationNode>[];
  final activity = <ConversationActivityPart>[];
  final texts = <ConversationNode>[];

  void flushTurn() {
    if (activity.isNotEmpty) {
      nodes.add(ConversationActivityNode(parts: List.unmodifiable(activity)));
      activity.clear();
    }
    nodes.addAll(texts);
    texts.clear();
  }

  for (final entry in entries) {
    final item = entry.item;
    if (item.isUserMessage) {
      if (groupActivity) flushTurn();
      nodes.add(ConversationUserNode(entry));
      continue;
    }
    if (item.isAssistantMessage) {
      for (var index = 0; index < item.blocks.length; index++) {
        final block = item.blocks[index];
        final blockId = '${item.id}:block:$index';
        if (block.type == 'text') {
          final node = ConversationTextNode(
            id: blockId,
            text: block.text,
            truncated: block.truncated,
          );
          if (groupActivity) {
            texts.add(node);
          } else {
            nodes.add(node);
          }
        } else if (block.type == 'thinking') {
          if (groupActivity) {
            activity.add(ConversationThinkingPart(
              id: blockId,
              text: block.text,
              truncated: block.truncated,
            ));
          } else {
            nodes.add(ConversationThinkingNode(
              id: blockId,
              text: block.text,
              truncated: block.truncated,
            ));
          }
        } else if (block.type == 'image' || block.type == 'document') {
          if (groupActivity) flushTurn();
          final mediaKey = block.mediaId ??
              (block.id.isNotEmpty ? block.id : block.name);
          nodes.add(ConversationMediaNode(
            id: '${block.type}:$mediaKey:$index',
            block: block,
          ));
        } else if (block.type == 'tool_use') {
          final special =
              block.name == 'AskUserQuestion' || block.name == 'ExitPlanMode';
          if (special) {
            if (groupActivity) flushTurn();
            nodes.add(ConversationToolNode(
              block: block,
              result: toolResults[block.id],
            ));
          } else if (groupActivity) {
            activity.add(ConversationToolPart(
              block: block,
              result: toolResults[block.id],
            ));
          } else {
            nodes.add(ConversationToolNode(
              block: block,
              result: toolResults[block.id],
            ));
          }
        }
      }
      continue;
    }
    if (item.isToolResult) {
      if (groupActivity) {
        activity.add(ConversationToolResultPart(item));
      } else {
        nodes.add(ConversationToolResultNode(item));
      }
    }
  }
  if (groupActivity) flushTurn();
  return nodes;
}
