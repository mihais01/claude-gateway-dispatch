import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter/material.dart';

import '../app_scope.dart';
import '../models/models.dart';
import '../screens/permission_screen.dart';
import '../services/api_client.dart';
import '../services/platform_files.dart';
import '../theme.dart';
import '../utils/conversation_merge.dart';
import '../utils/conversation_timeline.dart';
import 'common.dart';

class ConversationEntryTile extends StatelessWidget {
  const ConversationEntryTile({
    super.key,
    required this.entry,
    required this.toolResults,
    this.pendingInteractions = const [],
    this.onRetryPrompt,
    this.onOpenInteraction,
    this.onAnswerQuestion,
    this.sessionId = '',
  });

  final ConversationEntry entry;
  final Map<String, ConversationItem> toolResults;
  final List<Interaction> pendingInteractions;
  final void Function(PromptRecord prompt)? onRetryPrompt;
  final void Function(String interactionId)? onOpenInteraction;
  final Future<void> Function(
    Interaction interaction,
    Map<String, String> answers,
  )? onAnswerQuestion;
  final String sessionId;

  @override
  Widget build(BuildContext context) {
    final item = entry.item;
    if (item.isUserMessage) {
      return _UserMessageBubble(
        item: item,
        prompt: entry.prompt,
        onRetryPrompt: onRetryPrompt,
        sessionId: sessionId,
      );
    }
    if (item.isAssistantMessage) {
      return _AssistantMessageRow(
        item: item,
        toolResults: toolResults,
        pendingInteractions: pendingInteractions,
        onOpenInteraction: onOpenInteraction,
        onAnswerQuestion: onAnswerQuestion,
        sessionId: sessionId,
      );
    }
    if (item.isToolResult) {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 6),
        child: ToolCallCard(
          toolUseId: item.toolUseId ?? item.id,
          name: 'Tool result',
          input: null,
          result: item,
          sessionId: sessionId,
        ),
      );
    }
    return const SizedBox.shrink();
  }
}

class ConversationNodeTile extends StatelessWidget {
  const ConversationNodeTile({
    super.key,
    required this.node,
    required this.toolResults,
    this.sessionId = '',
    this.pendingInteractions = const [],
    this.onRetryPrompt,
    this.onOpenInteraction,
    this.onAnswerQuestion,
  });

  final ConversationNode node;
  final Map<String, ConversationItem> toolResults;
  final String sessionId;
  final List<Interaction> pendingInteractions;
  final void Function(PromptRecord prompt)? onRetryPrompt;
  final void Function(String interactionId)? onOpenInteraction;
  final Future<void> Function(
    Interaction interaction,
    Map<String, String> answers,
  )? onAnswerQuestion;

  @override
  Widget build(BuildContext context) {
    final current = node;
    if (current is ConversationUserNode) {
      return ConversationEntryTile(
        entry: current.entry,
        toolResults: toolResults,
        pendingInteractions: pendingInteractions,
        onRetryPrompt: onRetryPrompt,
        onOpenInteraction: onOpenInteraction,
        onAnswerQuestion: onAnswerQuestion,
        sessionId: sessionId,
      );
    }
    if (current is ConversationTextNode) {
      return AssistantTextTile(
        id: current.id,
        text: current.text,
        truncated: current.truncated,
      );
    }
    if (current is ConversationThinkingNode) {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 6),
        child: ThinkingBlockCard(
          id: current.id,
          text: current.text,
          truncated: current.truncated,
        ),
      );
    }
    if (current is ConversationToolNode) {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 6),
        child: _buildToolNode(context, current.block, current.result),
      );
    }
    if (current is ConversationToolResultNode) {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 6),
        child: ToolCallCard(
          toolUseId: current.result.toolUseId ?? current.result.id,
          name: 'Tool result',
          input: null,
          result: current.result,
          sessionId: sessionId,
        ),
      );
    }
    if (current is ConversationMediaNode) {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 6),
        child: _mediaBlockWidget(current.block, sessionId),
      );
    }
    if (current is ConversationActivityNode) {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 2),
        child: ActivityGroupCard(
          node: current,
          toolResults: toolResults,
          sessionId: sessionId,
        ),
      );
    }
    return const SizedBox.shrink();
  }

  Widget _buildToolNode(
    BuildContext context,
    ConversationBlock block,
    ConversationItem? result,
  ) {
    final pending = pendingInteractionForToolUse(
      toolName: block.name,
      input: block.input,
      interactions: pendingInteractions,
    );
    if (block.name == 'AskUserQuestion') {
      return _QuestionCallCard(
        key: Key('question-card-${block.id}'),
        input: block.input,
        interaction: pending,
        result: result,
        onAnswer: onAnswerQuestion,
      );
    }
    if (block.name == 'ExitPlanMode') {
      return _PlanCallCard(
        key: Key('plan-card-${block.id}'),
        input: block.input,
        interaction: pending,
        result: result,
        onOpen: onOpenInteraction == null || pending == null
            ? null
            : (_) => onOpenInteraction!(pending.id),
      );
    }
    return ToolCallCard(
      toolUseId: block.id,
      name: block.name,
      input: block.input,
      result: result,
      sessionId: sessionId,
    );
  }
}

Widget _mediaBlockWidget(ConversationBlock block, String sessionId) {
  if (block.type == 'image') {
    final mediaId = block.mediaId;
    if (mediaId != null && mediaId.isNotEmpty && sessionId.isNotEmpty) {
      return Align(
        alignment: Alignment.centerLeft,
        child: MediaImageView(
          sessionId: sessionId,
          mediaId: mediaId,
          mediaType: block.mediaType,
        ),
      );
    }
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        const Icon(Icons.image_outlined, size: 15),
        const SizedBox(width: 5),
        Text(block.mediaType ?? 'Image'),
      ],
    );
  }
  if (block.type == 'document') {
    return MediaDocumentTile(
      sessionId: sessionId,
      mediaId: block.mediaId,
      name: block.name.isEmpty ? 'document' : block.name,
      mediaType: block.mediaType,
      byteSize: block.byteSize,
    );
  }
  return const SizedBox.shrink();
}

class _AssistantAvatar extends StatelessWidget {
  const _AssistantAvatar();

  @override
  Widget build(BuildContext context) {
    final palette = CrcPalette.of(context);
    return Container(
      width: 26,
      height: 26,
      margin: const EdgeInsets.only(top: 1),
      decoration: BoxDecoration(
        color: palette.ghostSelected,
        shape: BoxShape.circle,
      ),
      child: Icon(Icons.auto_awesome, size: 14, color: palette.brand),
    );
  }
}

class AssistantTextTile extends StatelessWidget {
  const AssistantTextTile({
    super.key,
    required this.id,
    required this.text,
    required this.truncated,
  });

  final String id;
  final String text;
  final bool truncated;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Padding(
      key: Key('conversation-message-$id'),
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const _AssistantAvatar(),
          const SizedBox(width: 10),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                MarkdownText(text),
                if (truncated)
                  Padding(
                    padding: const EdgeInsets.only(top: 4),
                    child: Text(
                      'Message truncated',
                      style: theme.textTheme.labelSmall
                          ?.copyWith(color: theme.colorScheme.onSurfaceVariant),
                    ),
                  ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class ThinkingBlockCard extends StatelessWidget {
  const ThinkingBlockCard({
    super.key,
    required this.id,
    required this.text,
    required this.truncated,
  });

  final String id;
  final String text;
  final bool truncated;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final palette = CrcPalette.of(context);
    final preview = text.replaceAll(RegExp(r'\s+'), ' ');
    return Material(
      key: Key('thinking-card-$id'),
      color: palette.surface2,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(12),
        side: BorderSide(color: palette.border),
      ),
      clipBehavior: Clip.antiAlias,
      child: Theme(
        data: theme.copyWith(dividerColor: Colors.transparent),
        child: ExpansionTile(
          tilePadding: const EdgeInsets.symmetric(horizontal: 10),
          childrenPadding: const EdgeInsets.fromLTRB(10, 0, 10, 10),
          dense: true,
          leading: Icon(Icons.psychology_outlined,
              size: 18, color: scheme.onSurfaceVariant),
          title: Text(
            'Thinking',
            style: theme.textTheme.labelLarge
                ?.copyWith(fontWeight: FontWeight.w700),
          ),
          subtitle: preview.isEmpty
              ? null
              : Text(
                  preview,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.labelSmall
                      ?.copyWith(color: scheme.onSurfaceVariant),
                ),
          children: [
            ThinkingPanel(id: id, text: text, truncated: truncated),
          ],
        ),
      ),
    );
  }
}

class ThinkingPanel extends StatelessWidget {
  const ThinkingPanel({
    super.key,
    required this.id,
    required this.text,
    required this.truncated,
  });

  final String id;
  final String text;
  final bool truncated;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final palette = CrcPalette.of(context);
    return Container(
      key: Key('thinking-content-$id'),
      width: double.infinity,
      padding: const EdgeInsets.all(10),
      decoration: BoxDecoration(
        color: palette.codeBg,
        borderRadius: BorderRadius.circular(10),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(Icons.psychology_outlined,
                  size: 15, color: scheme.onSurfaceVariant),
              const SizedBox(width: 5),
              Text(
                'Thinking',
                style: theme.textTheme.labelSmall?.copyWith(
                  color: scheme.onSurfaceVariant,
                  fontWeight: FontWeight.w700,
                ),
              ),
            ],
          ),
          const SizedBox(height: 6),
          SelectableText(
            text,
            style: theme.textTheme.bodySmall?.copyWith(
              fontStyle: FontStyle.italic,
              color: scheme.onSurfaceVariant,
              height: 1.4,
            ),
          ),
          if (truncated)
            Padding(
              padding: const EdgeInsets.only(top: 4),
              child: Text(
                'Thinking truncated',
                style: theme.textTheme.labelSmall
                    ?.copyWith(color: scheme.onSurfaceVariant),
              ),
            ),
        ],
      ),
    );
  }
}

class ActivityGroupCard extends StatelessWidget {
  const ActivityGroupCard({
    super.key,
    required this.node,
    required this.toolResults,
    this.sessionId = '',
  });

  final ConversationActivityNode node;
  final Map<String, ConversationItem> toolResults;
  final String sessionId;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    var thinkingCount = 0;
    var toolCount = 0;
    var resultCount = 0;
    var hasResult = false;
    var anyFailed = false;
    for (final part in node.parts) {
      if (part is ConversationThinkingPart) {
        thinkingCount++;
      } else if (part is ConversationToolPart) {
        toolCount++;
        final result = part.result ?? toolResults[part.block.id];
        if (result != null) {
          hasResult = true;
          anyFailed = anyFailed || result.isError;
        }
      } else if (part is ConversationToolResultPart) {
        resultCount++;
        hasResult = true;
        anyFailed = anyFailed || part.result.isError;
      }
    }
    final labels = <String>[
      if (thinkingCount > 0) '$thinkingCount thinking',
      if (toolCount > 0) '$toolCount tool step${toolCount == 1 ? '' : 's'}',
      if (resultCount > 0) '$resultCount result${resultCount == 1 ? '' : 's'}',
    ];
    final title = labels.isEmpty ? 'Activity' : labels.join(' · ');
    return Material(
      key: Key('activity-group-${node.id}'),
      color: Colors.transparent,
      child: Theme(
        data: theme.copyWith(dividerColor: Colors.transparent),
        child: ExpansionTile(
          key: ValueKey('activity-expansion-${node.id}'),
          tilePadding: const EdgeInsets.symmetric(horizontal: 4),
          childrenPadding: const EdgeInsets.fromLTRB(4, 0, 4, 8),
          dense: true,
          visualDensity: VisualDensity.compact,
          shape: const Border(),
          collapsedShape: const Border(),
          iconColor: scheme.onSurfaceVariant,
          collapsedIconColor: scheme.onSurfaceVariant,
          title: Row(
            children: [
              Expanded(
                child: Text(
                  title,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.labelMedium?.copyWith(
                    color: scheme.onSurfaceVariant,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ),
              if (hasResult)
                Padding(
                  padding: const EdgeInsets.only(left: 8),
                  child: Text(
                    anyFailed ? 'Failed' : 'Done',
                    style: theme.textTheme.labelSmall?.copyWith(
                      color: anyFailed ? scheme.error : scheme.onSurfaceVariant,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
            ],
          ),
          children: [
            for (final part in node.parts)
              Padding(
                padding: const EdgeInsets.only(bottom: 8),
                child: switch (part) {
                  ConversationThinkingPart() => ThinkingPanel(
                      id: part.id,
                      text: part.text,
                      truncated: part.truncated,
                    ),
                  ConversationToolPart() => _ToolDetailCard(
                      block: part.block,
                      result: part.result ?? toolResults[part.block.id],
                      sessionId: sessionId,
                    ),
                  ConversationToolResultPart() =>
                    _ToolResultDetail(result: part.result, sessionId: sessionId),
                },
              ),
          ],
        ),
      ),
    );
  }
}

class _ToolDetailCard extends StatelessWidget {
  const _ToolDetailCard({
    required this.block,
    required this.result,
    this.sessionId = '',
  });

  final ConversationBlock block;
  final ConversationItem? result;
  final String sessionId;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final palette = CrcPalette.of(context);
    final failed = result?.isError == true;
    final summary = _toolSummary(block.input);
    final resultText = result?.content ?? '';
    final media = result?.media ?? const <MediaRef>[];
    final omittedImages =
        (result?.imageCount ?? 0) > media.where((m) => (m.mediaType ?? '').startsWith('image/')).length;
    final footer = [
      if (omittedImages)
        '${result!.imageCount} image${result!.imageCount == 1 ? '' : 's'}',
      if (result?.truncated == true) 'Output truncated',
    ].join(' · ');
    return Container(
      key: Key('activity-tool-${block.id}'),
      padding: const EdgeInsets.all(10),
      decoration: BoxDecoration(
        color: palette.surface1,
        borderRadius: BorderRadius.circular(10),
        border: Border.all(color: palette.border),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(
                failed ? Icons.error_outline : Icons.build_outlined,
                size: 16,
                color: failed ? scheme.error : scheme.onSurfaceVariant,
              ),
              const SizedBox(width: 6),
              Expanded(
                child: Text(
                  block.name.isEmpty ? 'Tool' : block.name,
                  style: theme.textTheme.labelMedium?.copyWith(
                    fontFamily: 'monospace',
                    fontWeight: FontWeight.w700,
                  ),
                ),
              ),
              if (result != null)
                Text(
                  failed ? 'Failed' : 'Done',
                  style: theme.textTheme.labelSmall?.copyWith(
                    color: failed ? scheme.error : scheme.onSurfaceVariant,
                    fontWeight: FontWeight.w600,
                  ),
                ),
            ],
          ),
          if (summary.isNotEmpty)
            Padding(
              padding: const EdgeInsets.only(top: 3),
              child: Text(
                summary,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: theme.textTheme.labelSmall
                    ?.copyWith(color: scheme.onSurfaceVariant),
              ),
            ),
          if (block.input != null)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: _CodePanel(label: 'Input', text: _prettyJson(block.input)),
            ),
          if (result != null)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: _CodePanel(
                label: failed ? 'Error' : 'Result',
                text: resultText.isEmpty ? '(no output)' : resultText,
                color: failed ? scheme.error : null,
                footer: footer,
              ),
            ),
          if (result != null && media.isNotEmpty)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  for (final item in media)
                    Padding(
                      padding: const EdgeInsets.only(bottom: 6),
                      child: _mediaRefWidget(item, sessionId),
                    ),
                ],
              ),
            ),
        ],
      ),
    );
  }
}

class _ToolResultDetail extends StatelessWidget {
  const _ToolResultDetail({required this.result, this.sessionId = ''});

  final ConversationItem result;
  final String sessionId;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final palette = CrcPalette.of(context);
    final media = result.media;
    final footer = [
      if (result.imageCount > 0 && media.isEmpty)
        '${result.imageCount} image${result.imageCount == 1 ? '' : 's'} omitted',
      if (result.truncated) 'Output truncated',
    ].join(' · ');
    return Container(
      key: Key('activity-result-${result.id}'),
      width: double.infinity,
      padding: const EdgeInsets.all(10),
      decoration: BoxDecoration(
        color: palette.surface1,
        borderRadius: BorderRadius.circular(10),
        border: Border.all(color: palette.border),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          _CodePanel(
            label: result.isError ? 'Tool error' : 'Tool result',
            text: result.content.isEmpty ? '(no output)' : result.content,
            color: result.isError ? scheme.error : null,
            footer: footer,
          ),
          if (media.isNotEmpty)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  for (final item in media)
                    Padding(
                      padding: const EdgeInsets.only(bottom: 6),
                      child: _mediaRefWidget(item, sessionId),
                    ),
                ],
              ),
            ),
        ],
      ),
    );
  }
}

Widget _mediaRefWidget(MediaRef item, String sessionId) {
  final mediaType = item.mediaType ?? '';
  if (mediaType.startsWith('image/')) {
    return MediaImageView(
      sessionId: sessionId,
      mediaId: item.id,
      mediaType: item.mediaType,
      height: 150,
    );
  }
  return MediaDocumentTile(
    sessionId: sessionId,
    mediaId: item.id,
    name: item.name ?? 'document',
    mediaType: item.mediaType,
    byteSize: item.byteSize,
  );
}

List<String> _questionTextsFromInput(Object? input) {
  if (input is! Map) return const [];
  final raw = input['questions'];
  if (raw is! List) return const [];
  return raw
      .whereType<Map>()
      .map((item) => item['question'])
      .whereType<String>()
      .map((text) => text.trim())
      .where((text) => text.isNotEmpty)
      .toList(growable: false);
}

Interaction? pendingInteractionForToolUse({
  required String toolName,
  required Object? input,
  required List<Interaction> interactions,
}) {
  if (toolName == 'AskUserQuestion') {
    final inputTexts = _questionTextsFromInput(input);
    for (final interaction in interactions) {
      if (!interaction.isQuestion || !interaction.isPending) continue;
      final texts = interaction.questions.map((item) => item.question.trim()).toList();
      if (inputTexts.isEmpty || texts.isEmpty) return interaction;
      if (texts.length == inputTexts.length && texts.first == inputTexts.first) {
        return interaction;
      }
    }
    return null;
  }
  if (toolName == 'ExitPlanMode') {
    for (final interaction in interactions) {
      if (interaction.isPlan && interaction.isPending) return interaction;
    }
  }
  return null;
}

class _UserMessageBubble extends StatelessWidget {
  const _UserMessageBubble({
    required this.item,
    required this.prompt,
    required this.onRetryPrompt,
    required this.sessionId,
  });

  final ConversationItem item;
  final PromptRecord? prompt;
  final void Function(PromptRecord prompt)? onRetryPrompt;
  final String sessionId;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final palette = CrcPalette.of(context);
    final scheme = theme.colorScheme;
    final textBlocks =
        item.blocks.where((block) => block.type == 'text').toList();
    final images =
        item.blocks.where((block) => block.type == 'image').toList();
    final documents =
        item.blocks.where((block) => block.type == 'document').toList();
    final attachments = prompt?.attachments ?? const <AttachmentInfo>[];
    return Align(
      alignment: Alignment.centerRight,
      child: Container(
        key: Key('conversation-message-${item.id}'),
        constraints: const BoxConstraints(maxWidth: 330),
        margin: const EdgeInsets.symmetric(vertical: 5),
        padding: const EdgeInsets.fromLTRB(13, 10, 13, 10),
        decoration: BoxDecoration(
          color: palette.bubble,
          borderRadius: BorderRadius.circular(16),
          border: Border.all(color: palette.border),
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            for (final block in textBlocks) ...[
              MarkdownText(block.text),
              if (block.truncated)
                Padding(
                  padding: const EdgeInsets.only(top: 4),
                  child: Text(
                    'Message truncated',
                    style: theme.textTheme.labelSmall
                        ?.copyWith(color: scheme.onSurfaceVariant),
                  ),
                ),
            ],
            for (final block in images)
              Padding(
                padding: const EdgeInsets.only(top: 6),
                child: _imageBlockWidget(context, block, sessionId),
              ),
            for (final block in documents)
              Padding(
                padding: const EdgeInsets.only(top: 6),
                child: MediaDocumentTile(
                  sessionId: sessionId,
                  mediaId: block.mediaId,
                  name: block.name.isEmpty ? 'document' : block.name,
                  mediaType: block.mediaType,
                  byteSize: block.byteSize,
                ),
              ),
            for (final attachment in attachments)
              Padding(
                padding: const EdgeInsets.only(top: 6),
                child: (attachment.mediaType.startsWith('image/'))
                    ? MediaImageView(
                        sessionId: sessionId,
                        mediaId: attachment.id,
                        mediaType: attachment.mediaType,
                        attachment: true,
                        height: 150,
                      )
                    : MediaDocumentTile(
                        sessionId: sessionId,
                        mediaId: attachment.id,
                        name: attachment.filename,
                        mediaType: attachment.mediaType,
                        byteSize: attachment.sizeBytes,
                        attachment: true,
                      ),
              ),
            if (prompt != null)
              _PromptDeliveryRow(
                  prompt: prompt!, onRetryPrompt: onRetryPrompt),
          ],
        ),
      ),
    );
  }
}

Widget _imageBlockWidget(
  BuildContext context,
  ConversationBlock block,
  String sessionId,
) {
  if (block.mediaId != null &&
      block.mediaId!.isNotEmpty &&
      sessionId.isNotEmpty) {
    return MediaImageView(
      sessionId: sessionId,
      mediaId: block.mediaId!,
      mediaType: block.mediaType,
    );
  }
  final theme = Theme.of(context);
  return Row(
    mainAxisSize: MainAxisSize.min,
    children: [
      Icon(Icons.image_outlined,
          size: 15, color: theme.colorScheme.onSurfaceVariant),
      const SizedBox(width: 5),
      Text(
        block.mediaType ?? 'Image',
        style: theme.textTheme.labelSmall
            ?.copyWith(color: theme.colorScheme.onSurfaceVariant),
      ),
    ],
  );
}

class _PromptDeliveryRow extends StatelessWidget {
  const _PromptDeliveryRow({required this.prompt, required this.onRetryPrompt});

  final PromptRecord prompt;
  final void Function(PromptRecord prompt)? onRetryPrompt;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final uncertain = prompt.status == PromptStatus.deliveryUncertain;
    final failed = prompt.status == PromptStatus.failed;
    final showBadge = prompt.status != PromptStatus.confirmed;
    final hasError = prompt.error != null && prompt.error!.isNotEmpty;
    final hasDetail = prompt.detail != null && prompt.detail!.isNotEmpty;
    final canRetry =
        (failed || uncertain) && onRetryPrompt != null && !prompt.status.isActive;
    if (!showBadge && !hasError && !hasDetail && !canRetry) {
      return const SizedBox.shrink();
    }
    return Padding(
      padding: const EdgeInsets.only(top: 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (showBadge) PromptStatusBadge(prompt.status),
          if (uncertain)
            Padding(
              padding: const EdgeInsets.only(top: 5),
              child: Text(
                'Delivery is uncertain. Check the session before resending.',
                style: theme.textTheme.labelSmall?.copyWith(color: scheme.tertiary),
              ),
            ),
          if (hasError)
            Padding(
              padding: const EdgeInsets.only(top: 5),
              child: Text(
                prompt.error!,
                style: theme.textTheme.labelSmall?.copyWith(color: scheme.error),
              ),
            ),
          if (hasDetail)
            Padding(
              padding: const EdgeInsets.only(top: 5),
              child: Text(
                prompt.detail!,
                style: theme.textTheme.labelSmall
                    ?.copyWith(color: scheme.onSurfaceVariant),
              ),
            ),
          if (canRetry)
            Align(
              alignment: Alignment.centerRight,
              child: TextButton.icon(
                key: Key('prompt-retry-${prompt.id}'),
                onPressed: () => onRetryPrompt!(prompt),
                icon: const Icon(Icons.refresh, size: 16),
                label: Text(uncertain ? 'Resend as new prompt…' : 'Retry'),
              ),
            ),
        ],
      ),
    );
  }
}

class _AssistantMessageRow extends StatelessWidget {
  const _AssistantMessageRow({
    required this.item,
    required this.toolResults,
    required this.pendingInteractions,
    this.onOpenInteraction,
    this.onAnswerQuestion,
    this.sessionId = '',
  });

  final ConversationItem item;
  final Map<String, ConversationItem> toolResults;
  final List<Interaction> pendingInteractions;
  final void Function(String interactionId)? onOpenInteraction;
  final Future<void> Function(
    Interaction interaction,
    Map<String, String> answers,
  )? onAnswerQuestion;
  final String sessionId;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final palette = CrcPalette.of(context);
    return Padding(
      key: Key('conversation-message-${item.id}'),
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Container(
            width: 26,
            height: 26,
            margin: const EdgeInsets.only(top: 1),
            decoration: BoxDecoration(
              color: palette.ghostSelected,
              shape: BoxShape.circle,
            ),
            child: Icon(Icons.auto_awesome,
                size: 14, color: palette.brand),
          ),
          const SizedBox(width: 10),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                for (final block in item.blocks) ...[
                  if (block.type == 'text') ...[
                    MarkdownText(block.text),
                    if (block.truncated)
                      Padding(
                        padding: const EdgeInsets.only(top: 4),
                        child: Text(
                          'Message truncated',
                          style: theme.textTheme.labelSmall
                              ?.copyWith(color: theme.colorScheme.onSurfaceVariant),
                        ),
                      ),
                    const SizedBox(height: 6),
                  ] else if (block.type == 'tool_use') ...[
                    if (block.name == 'AskUserQuestion')
                      _QuestionCallCard(
                        key: Key('question-card-${block.id}'),
                        input: block.input,
                        interaction: pendingInteractionForToolUse(
                          toolName: block.name,
                          input: block.input,
                          interactions: pendingInteractions,
                        ),
                        result: toolResults[block.id],
                        onAnswer: onAnswerQuestion,
                      )
                    else if (block.name == 'ExitPlanMode')
                      _PlanCallCard(
                        key: Key('plan-card-${block.id}'),
                        input: block.input,
                        interaction: pendingInteractionForToolUse(
                          toolName: block.name,
                          input: block.input,
                          interactions: pendingInteractions,
                        ),
                        result: toolResults[block.id],
                        onOpen: onOpenInteraction == null
                            ? null
                            : (interaction) => onOpenInteraction!(interaction.id),
                      )
                    else
                      ToolCallCard(
                        toolUseId: block.id,
                        name: block.name,
                        input: block.input,
                        result: toolResults[block.id],
                        sessionId: sessionId,
                      ),
                    const SizedBox(height: 6),
                  ],
                ],
              ],
            ),
          ),
        ],
      ),
    );
  }
}

List<QuestionData> _questionsFromInput(Object? input) {
  if (input is! Map) return const [];
  final raw = input['questions'];
  if (raw is! List) return const [];
  return raw
      .whereType<Map>()
      .map((item) => QuestionData.fromJson(
            item.map((key, value) => MapEntry(key.toString(), value)),
          ))
      .where((question) => question.question.trim().isNotEmpty)
      .toList(growable: false);
}

class _QuestionCallCard extends StatelessWidget {
  const _QuestionCallCard({
    super.key,
    required this.input,
    required this.interaction,
    required this.result,
    this.onAnswer,
  });

  final Object? input;
  final Interaction? interaction;
  final ConversationItem? result;
  final Future<void> Function(
    Interaction interaction,
    Map<String, String> answers,
  )? onAnswer;

  @override
  Widget build(BuildContext context) {
    final active = interaction;
    if (active != null && active.isPending && onAnswer != null) {
      return _InlineQuestionForm(interaction: active, onAnswer: onAnswer!);
    }
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final questions = active?.questions ?? _questionsFromInput(input);
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(Icons.help_outline, size: 18, color: scheme.primary),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    'Question from Claude',
                    style: theme.textTheme.titleSmall
                        ?.copyWith(fontWeight: FontWeight.w700),
                  ),
                ),
              ],
            ),
            if (questions.isEmpty)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Text(
                  active?.displaySummary ?? 'Question details are no longer available.',
                  style: theme.textTheme.bodySmall
                      ?.copyWith(color: scheme.onSurfaceVariant),
                ),
              )
            else
              for (final question in questions)
                Padding(
                  padding: const EdgeInsets.only(top: 10),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      if (question.header.isNotEmpty)
                        Text(
                          question.header.toUpperCase(),
                          style: theme.textTheme.labelSmall?.copyWith(
                            color: scheme.primary,
                            fontWeight: FontWeight.w700,
                            letterSpacing: 0.4,
                          ),
                        ),
                      const SizedBox(height: 2),
                      Text(
                        question.question,
                        style: theme.textTheme.bodyMedium
                            ?.copyWith(fontWeight: FontWeight.w600),
                      ),
                      for (final option in question.options)
                        Padding(
                          padding: const EdgeInsets.only(top: 5),
                          child: Row(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Icon(
                                question.multiSelect
                                    ? Icons.check_box_outline_blank
                                    : Icons.radio_button_unchecked,
                                size: 18,
                                color: scheme.onSurfaceVariant,
                              ),
                              const SizedBox(width: 7),
                              Expanded(
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: [
                                    Text(option.label,
                                        style: theme.textTheme.bodySmall),
                                    if (option.description.isNotEmpty)
                                      Text(
                                        option.description,
                                        style: theme.textTheme.labelSmall
                                            ?.copyWith(color: scheme.onSurfaceVariant),
                                      ),
                                  ],
                                ),
                              ),
                            ],
                          ),
                        ),
                    ],
                  ),
                ),
            if (result != null && result!.content.trim().isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Text(
                  result!.content.trim(),
                  maxLines: 3,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.labelSmall
                      ?.copyWith(color: scheme.onSurfaceVariant),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _InlineQuestionForm extends StatefulWidget {
  const _InlineQuestionForm({required this.interaction, required this.onAnswer});

  final Interaction interaction;
  final Future<void> Function(
    Interaction interaction,
    Map<String, String> answers,
  ) onAnswer;

  @override
  State<_InlineQuestionForm> createState() => _InlineQuestionFormState();
}

class _InlineQuestionFormState extends State<_InlineQuestionForm> {
  bool _busy = false;
  String? _error;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    return Card(
      key: Key('inline-question-${widget.interaction.id}'),
      child: Padding(
        padding: const EdgeInsets.all(14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                Icon(Icons.help_outline, size: 18, color: scheme.primary),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    'Question from Claude',
                    style: theme.textTheme.titleSmall
                        ?.copyWith(fontWeight: FontWeight.w700),
                  ),
                ),
                StatusBadge(
                  label: 'WAITING FOR ANSWER',
                  color: scheme.tertiary,
                ),
              ],
            ),
            const SizedBox(height: 10),
            QuestionForm(
              interaction: widget.interaction,
              busy: _busy,
              expired: DateTime.now().isAfter(widget.interaction.expiresAt),
              error: _error,
              onSubmit: (answers) async {
                setState(() {
                  _busy = true;
                  _error = null;
                });
                try {
                  await widget.onAnswer(widget.interaction, answers);
                  if (mounted) setState(() => _busy = false);
                } on ApiException catch (error) {
                  if (!mounted) return;
                  setState(() {
                    _busy = false;
                    _error = error.message;
                  });
                } catch (_) {
                  if (!mounted) return;
                  setState(() {
                    _busy = false;
                    _error = 'Could not submit the answer.';
                  });
                }
              },
            ),
          ],
        ),
      ),
    );
  }
}

String _planTextFromInput(Object? input) {
  if (input is Map) {
    final plan = input['plan'];
    if (plan is String) return plan.trim();
  }
  return '';
}

String _planTitle(String plan, Interaction? interaction) {
  for (final line in plan.split('\n')) {
    final cleaned = line.replaceFirst(RegExp(r'^#+\s*'), '').trim();
    if (cleaned.isNotEmpty) return cleaned;
  }
  if (interaction != null && interaction.displaySummary.trim().isNotEmpty) {
    return interaction.displaySummary;
  }
  return 'Plan ready for review';
}

String _planPreview(String plan) {
  final lines = plan
      .split('\n')
      .map((line) => line.replaceFirst(RegExp(r'^#+\s*'), '').trim())
      .where((line) => line.isNotEmpty)
      .skip(1)
      .join(' ');
  if (lines.length <= 320) return lines;
  return '${lines.substring(0, 320)}…';
}

class _PlanCallCard extends StatelessWidget {
  const _PlanCallCard({
    super.key,
    required this.input,
    required this.interaction,
    required this.result,
    this.onOpen,
  });

  final Object? input;
  final Interaction? interaction;
  final ConversationItem? result;
  final void Function(Interaction interaction)? onOpen;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final plan = interaction?.planText ?? _planTextFromInput(input);
    final title = _planTitle(plan, interaction);
    final preview = _planPreview(plan);
    final pending = interaction != null && interaction!.isPending;
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(Icons.description_outlined, size: 18, color: scheme.primary),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    'Plan from Claude',
                    style: theme.textTheme.titleSmall
                        ?.copyWith(fontWeight: FontWeight.w700),
                  ),
                ),
                if (pending)
                  StatusBadge(label: 'PLAN READY', color: scheme.tertiary),
              ],
            ),
            const SizedBox(height: 8),
            Text(
              title,
              style: theme.textTheme.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
            ),
            if (preview.isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(top: 4),
                child: Text(
                  preview,
                  maxLines: 3,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.bodySmall
                      ?.copyWith(color: scheme.onSurfaceVariant),
                ),
              ),
            if (pending && onOpen != null)
              Align(
                alignment: Alignment.centerRight,
                child: Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: FilledButton.tonalIcon(
                    key: Key('plan-review-${interaction!.id}'),
                    onPressed: () => onOpen!(interaction!),
                    icon: const Icon(Icons.rule, size: 18),
                    label: const Text('Review plan'),
                  ),
                ),
              ),
            if (!pending && result != null && result!.content.trim().isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Text(
                  result!.content.trim(),
                  maxLines: 3,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.labelSmall
                      ?.copyWith(color: scheme.onSurfaceVariant),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class ToolCallCard extends StatelessWidget {
  const ToolCallCard({
    super.key,
    required this.toolUseId,
    required this.name,
    required this.input,
    this.result,
    this.sessionId = '',
  });

  final String toolUseId;
  final String name;
  final Object? input;
  final ConversationItem? result;
  final String sessionId;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final palette = CrcPalette.of(context);
    final failed = result?.isError == true;
    final summary = _toolSummary(input);
    final resultText = result?.content ?? '';
    final hasResult = result != null;
    return Material(
      key: Key('tool-card-$toolUseId'),
      color: palette.surface2,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(12),
        side: BorderSide(color: palette.border),
      ),
      clipBehavior: Clip.antiAlias,
      child: Theme(
        data: theme.copyWith(dividerColor: Colors.transparent),
        child: ExpansionTile(
          tilePadding: const EdgeInsets.symmetric(horizontal: 10),
          childrenPadding: const EdgeInsets.fromLTRB(10, 0, 10, 10),
          dense: true,
          leading: Icon(
            failed ? Icons.error_outline : Icons.build_outlined,
            size: 18,
            color: failed ? scheme.error : scheme.onSurfaceVariant,
          ),
          title: Text(
            name.isEmpty ? 'Tool' : name,
            style: theme.textTheme.labelLarge?.copyWith(
              fontFamily: 'monospace',
              fontWeight: FontWeight.w700,
            ),
          ),
          subtitle: summary.isEmpty
              ? null
              : Text(
                  summary,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.labelSmall
                      ?.copyWith(color: scheme.onSurfaceVariant),
                ),
          children: [
            if (input != null && !(input is Map && input.toString().isEmpty))
              _CodePanel(
                label: 'Input',
                text: _prettyJson(input),
              ),
            if (input != null && hasResult) const SizedBox(height: 8),
            if (hasResult)
              _CodePanel(
                label: failed ? 'Error' : 'Result',
                text: resultText.isEmpty ? '(no output)' : resultText,
                color: failed ? scheme.error : null,
                footer: [
                  if (result!.imageCount > 0 && result!.media.isEmpty)
                    '${result!.imageCount} image${result!.imageCount == 1 ? '' : 's'} omitted',
                  if (result!.truncated) 'Output truncated',
                ].join(' · '),
              ),
            if (hasResult && result!.media.isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    for (final item in result!.media)
                      Padding(
                        padding: const EdgeInsets.only(bottom: 6),
                        child: _mediaRefWidget(item, sessionId),
                      ),
                  ],
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _CodePanel extends StatelessWidget {
  const _CodePanel({
    required this.label,
    required this.text,
    this.color,
    this.footer = '',
  });

  final String label;
  final String text;
  final Color? color;
  final String footer;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final palette = CrcPalette.of(context);
    final scheme = theme.colorScheme;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          label,
          style: theme.textTheme.labelSmall
              ?.copyWith(color: scheme.onSurfaceVariant, fontWeight: FontWeight.w700),
        ),
        const SizedBox(height: 4),
        Container(
          width: double.infinity,
          padding: const EdgeInsets.all(9),
          decoration: BoxDecoration(
            color: palette.codeBg,
            borderRadius: BorderRadius.circular(8),
          ),
          child: SelectableText(
            text,
            style: theme.textTheme.bodySmall?.copyWith(
              fontFamily: 'monospace',
              fontSize: 12,
              color: color,
            ),
          ),
        ),
        if (footer.isNotEmpty)
          Padding(
            padding: const EdgeInsets.only(top: 4),
            child: Text(
              footer,
              style: theme.textTheme.labelSmall
                  ?.copyWith(color: scheme.onSurfaceVariant),
            ),
          ),
      ],
    );
  }
}

String _toolSummary(Object? input) {
  if (input is Map) {
    final questions = input['questions'];
    if (questions is List && questions.isNotEmpty) {
      return '${questions.length} question${questions.length == 1 ? '' : 's'}';
    }
    final plan = input['plan'];
    if (plan is String && plan.trim().isNotEmpty) {
      return _planTitle(plan, null);
    }
    for (final key in const [
      'description',
      'command',
      'file_path',
      'path',
      'pattern',
      'query',
      'url',
      'prompt',
    ]) {
      final value = input[key];
      if (value is String && value.trim().isNotEmpty) {
        return value.trim().replaceAll(RegExp(r'\s+'), ' ');
      }
    }
  }
  final text = _prettyJson(input).replaceAll(RegExp(r'\s+'), ' ');
  if (text.length <= 90) return text;
  return '${text.substring(0, 90)}…';
}

String _prettyJson(Object? value) {
  if (value == null) return '';
  try {
    return const JsonEncoder.withIndent('  ').convert(value);
  } catch (_) {
    return value.toString();
  }
}

class MediaImageView extends StatelessWidget {
  const MediaImageView({
    super.key,
    required this.sessionId,
    required this.mediaId,
    this.mediaType,
    this.attachment = false,
    this.height = 170,
  });

  final String sessionId;
  final String mediaId;
  final String? mediaType;
  final bool attachment;
  final double height;

  @override
  Widget build(BuildContext context) {
    final controller = AppScope.of(context);
    return FutureBuilder<Uint8List>(
      future: controller.loadMediaBytes(
        sessionId,
        mediaId,
        attachment: attachment,
      ),
      builder: (context, snapshot) {
        final theme = Theme.of(context);
        final scheme = theme.colorScheme;
        if (snapshot.hasData) {
          final bytes = snapshot.data!;
          return GestureDetector(
            key: Key('media-image-$mediaId'),
            behavior: HitTestBehavior.opaque,
            onTap: () => _showImageViewer(context, bytes, mediaType),
            child: ClipRRect(
              borderRadius: BorderRadius.circular(10),
              child: Image.memory(
                bytes,
                height: height,
                fit: BoxFit.cover,
                gaplessPlayback: true,
                errorBuilder: (_, _, _) =>
                    _mediaPlaceholder(context, 'Image could not be decoded'),
              ),
            ),
          );
        }
        if (snapshot.hasError) {
          return _mediaPlaceholder(context, 'Image unavailable');
        }
        return Padding(
          padding: const EdgeInsets.symmetric(vertical: 8),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              const SizedBox(
                width: 16,
                height: 16,
                child: CircularProgressIndicator(strokeWidth: 2),
              ),
              const SizedBox(width: 8),
              Text(
                'Loading image…',
                style: theme.textTheme.labelSmall
                    ?.copyWith(color: scheme.onSurfaceVariant),
              ),
            ],
          ),
        );
      },
    );
  }
}

Widget _mediaPlaceholder(BuildContext context, String message) {
  final theme = Theme.of(context);
  final palette = CrcPalette.of(context);
  return Container(
    padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
    decoration: BoxDecoration(
      color: palette.surface2,
      borderRadius: BorderRadius.circular(10),
      border: Border.all(color: palette.border),
    ),
    child: Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Icon(Icons.broken_image_outlined,
            size: 16, color: theme.colorScheme.onSurfaceVariant),
        const SizedBox(width: 6),
        Text(
          message,
          style: theme.textTheme.labelSmall
              ?.copyWith(color: theme.colorScheme.onSurfaceVariant),
        ),
      ],
    ),
  );
}

void _showImageViewer(BuildContext context, Uint8List bytes, String? mediaType) {
  showDialog<void>(
    context: context,
    builder: (dialogContext) => Dialog(
      backgroundColor: Colors.black,
      insetPadding: const EdgeInsets.all(12),
      child: Stack(
        children: [
          InteractiveViewer(
            minScale: 0.5,
            maxScale: 5,
            child: Center(
              child: Image.memory(bytes, fit: BoxFit.contain),
            ),
          ),
          Positioned(
            top: 4,
            right: 4,
            child: IconButton(
              tooltip: 'Close',
              color: Colors.white,
              icon: const Icon(Icons.close),
              onPressed: () => Navigator.of(dialogContext).pop(),
            ),
          ),
        ],
      ),
    ),
  );
}

bool _isTextMedia(String? mediaType) {
  final value = (mediaType ?? '').toLowerCase();
  return value.startsWith('text/') ||
      value.contains('json') ||
      value.contains('xml') ||
      value.contains('csv') ||
      value.contains('yaml');
}

String _formatByteSize(int? bytes) {
  if (bytes == null || bytes <= 0) return '0 B';
  if (bytes < 1024) return '$bytes B';
  if (bytes < 1024 * 1024) {
    return '${(bytes / 1024).toStringAsFixed(1)} KB';
  }
  return '${(bytes / (1024 * 1024)).toStringAsFixed(1)} MB';
}

class MediaDocumentTile extends StatefulWidget {
  const MediaDocumentTile({
    super.key,
    required this.sessionId,
    required this.mediaId,
    required this.name,
    this.mediaType,
    this.byteSize,
    this.attachment = false,
  });

  final String sessionId;
  final String? mediaId;
  final String name;
  final String? mediaType;
  final int? byteSize;
  final bool attachment;

  @override
  State<MediaDocumentTile> createState() => _MediaDocumentTileState();
}

class _MediaDocumentTileState extends State<MediaDocumentTile> {
  bool _busy = false;

  Future<Uint8List?> _fetch() async {
    final mediaId = widget.mediaId;
    if (mediaId == null || mediaId.isEmpty || widget.sessionId.isEmpty) {
      return null;
    }
    return AppScope.of(context).loadMediaBytes(
      widget.sessionId,
      mediaId,
      attachment: widget.attachment,
    );
  }

  void _showMessage(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(message)),
    );
  }

  Future<void> _view() async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      final bytes = await _fetch();
      if (!mounted) return;
      if (bytes == null) {
        _showMessage('Document unavailable');
        return;
      }
      const limit = 256 * 1024;
      final slice = bytes.length > limit ? bytes.sublist(0, limit) : bytes;
      final text = utf8.decode(slice, allowMalformed: true);
      final truncated = bytes.length > limit;
      await showDialog<void>(
        context: context,
        builder: (dialogContext) => AlertDialog(
          title: Text(
            widget.name,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
          ),
          content: SizedBox(
            width: double.maxFinite,
            child: SingleChildScrollView(
              child: SelectableText(
                truncated ? '$text\n\n[Preview truncated]' : text,
                style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
              ),
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(dialogContext).pop(),
              child: const Text('Close'),
            ),
          ],
        ),
      );
    } on ApiException catch (error) {
      if (!error.isUnauthorized) _showMessage(error.message);
    } catch (_) {
      _showMessage('Could not load document');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _save() async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      final bytes = await _fetch();
      if (!mounted) return;
      if (bytes == null) {
        _showMessage('Document unavailable');
        return;
      }
      final saved = await PlatformFiles.instance.saveBytes(
        name: widget.name,
        mime: widget.mediaType ?? 'application/octet-stream',
        bytes: bytes,
      );
      _showMessage(saved ? 'Saved ${widget.name}' : 'Save cancelled');
    } on ApiException catch (error) {
      if (!error.isUnauthorized) _showMessage(error.message);
    } catch (_) {
      _showMessage('Could not save document');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final palette = CrcPalette.of(context);
    final available =
        widget.mediaId != null && widget.mediaId!.isNotEmpty && widget.sessionId.isNotEmpty;
    final subtitle = [
      _formatByteSize(widget.byteSize),
      widget.mediaType ?? 'file',
    ].join(' · ');
    return Container(
      key: Key('document-${widget.mediaId ?? widget.name}'),
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
      decoration: BoxDecoration(
        color: palette.surface2,
        borderRadius: BorderRadius.circular(10),
        border: Border.all(color: palette.border),
      ),
      child: Row(
        children: [
          Icon(Icons.description_outlined, size: 20, color: scheme.onSurfaceVariant),
          const SizedBox(width: 8),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  widget.name,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.bodySmall
                      ?.copyWith(fontWeight: FontWeight.w600),
                ),
                Text(
                  available ? subtitle : 'Unavailable on workstation',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.labelSmall
                      ?.copyWith(color: scheme.onSurfaceVariant),
                ),
              ],
            ),
          ),
          if (_busy)
            const Padding(
              padding: EdgeInsets.all(8),
              child: SizedBox(
                width: 16,
                height: 16,
                child: CircularProgressIndicator(strokeWidth: 2),
              ),
            )
          else if (available) ...[
            if (_isTextMedia(widget.mediaType))
              IconButton(
                key: Key('document-view-${widget.mediaId}'),
                tooltip: 'View document',
                icon: const Icon(Icons.visibility_outlined, size: 20),
                onPressed: _view,
              ),
            IconButton(
              key: Key('document-save-${widget.mediaId}'),
              tooltip: 'Save document',
              icon: const Icon(Icons.download_outlined, size: 20),
              onPressed: _save,
            ),
          ],
        ],
      ),
    );
  }
}
