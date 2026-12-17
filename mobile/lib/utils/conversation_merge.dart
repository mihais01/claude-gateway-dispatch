import '../models/models.dart';

class ConversationEntry {
  const ConversationEntry({
    required this.item,
    this.prompt,
    this.optimistic = false,
  });

  final ConversationItem item;
  final PromptRecord? prompt;
  final bool optimistic;
}

String _normalizePromptText(String value) =>
    value.split(RegExp(r'\s+')).where((part) => part.isNotEmpty).join(' ');

/// Merges transcript messages with device prompt records so each prompt appears
/// once, with delivery state attached inline. Recomputes deterministically.
List<ConversationEntry> buildConversationEntries({
  required List<ConversationItem> items,
  required List<PromptRecord> prompts,
  String sessionId = '',
}) {
  final sortedPrompts = prompts
      .where((prompt) =>
          sessionId.isEmpty ||
          prompt.sessionId.isEmpty ||
          prompt.sessionId == sessionId)
      .toList()
    ..sort((a, b) => a.createdAt.compareTo(b.createdAt));
  final usedPromptIds = <String>{};
  final attachedToolUseIds = <String>{
    for (final item in items)
      if (item.isAssistantMessage)
        for (final block in item.blocks)
          if (block.type == 'tool_use' && block.id.isNotEmpty) block.id,
  };
  final entries = <ConversationEntry>[];
  for (final item in items) {
    if (item.isToolResult &&
        item.toolUseId != null &&
        attachedToolUseIds.contains(item.toolUseId)) {
      continue;
    }
    PromptRecord? matched;
    if (item.isUserMessage) {
      final text = _normalizePromptText(item.plainText);
      for (final prompt in sortedPrompts) {
        if (usedPromptIds.contains(prompt.id)) continue;
        if (prompt.status == PromptStatus.failed ||
            prompt.status == PromptStatus.deliveryUncertain) {
          continue;
        }
        if (_normalizePromptText(prompt.prompt) != text) continue;
        final delta = item.timestamp.difference(prompt.createdAt).abs();
        if (item.tsMs == 0 || delta <= const Duration(minutes: 10)) {
          matched = prompt;
          usedPromptIds.add(prompt.id);
          break;
        }
      }
    }
    entries.add(ConversationEntry(item: item, prompt: matched));
  }
  for (final prompt in sortedPrompts) {
    if (usedPromptIds.contains(prompt.id)) continue;
    final optimistic = ConversationItem(
      kind: 'user_message',
      id: 'prompt:${prompt.id}',
      tsMs: prompt.createdAt.millisecondsSinceEpoch,
      blocks: [
        ConversationBlock(type: 'text', text: prompt.prompt),
      ],
    );
    entries.add(ConversationEntry(
      item: optimistic,
      prompt: prompt,
      optimistic: true,
    ));
  }
  entries.sort((a, b) {
    final byTime = a.item.timestamp.compareTo(b.item.timestamp);
    if (byTime != 0) return byTime;
    if (a.optimistic != b.optimistic) return a.optimistic ? 1 : -1;
    return 0;
  });
  return entries;
}
