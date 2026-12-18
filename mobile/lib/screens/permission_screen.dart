import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';

import '../app_scope.dart';
import '../models/models.dart';
import '../services/api_client.dart';
import '../theme.dart';
import '../widgets/common.dart';

class PermissionScreen extends StatefulWidget {
  const PermissionScreen({super.key, required this.interactionId});

  final String interactionId;

  @override
  State<PermissionScreen> createState() => _PermissionScreenState();
}

class _PermissionScreenState extends State<PermissionScreen> {
  final _rejectController = TextEditingController();
  Timer? _ticker;
  String? _error;

  @override
  void initState() {
    super.initState();
    _ticker = Timer.periodic(const Duration(seconds: 1), (_) {
      if (mounted) setState(() {});
    });
  }

  @override
  void dispose() {
    _ticker?.cancel();
    _rejectController.dispose();
    super.dispose();
  }

  Future<void> _respond(Interaction interaction, String action) async {
    final controller = AppScope.of(context);
    if (controller.respondingIds.contains(interaction.id)) return;
    setState(() => _error = null);
    if (action == 'revise' && _rejectController.text.trim().isEmpty) {
      setState(() => _error = 'Enter feedback to revise the plan.');
      return;
    }
    if (action == 'approve' && interaction.isHighRisk) {
      final confirmed = await showDialog<bool>(
        context: context,
        builder: (dialogContext) => AlertDialog(
          title: const Text('Confirm high-risk action'),
          content: SingleChildScrollView(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: [
                const Text(
                  'This command matches patterns that can delete data or change repository state.',
                ),
                const SizedBox(height: 10),
                Container(
                  width: double.infinity,
                  padding: const EdgeInsets.all(10),
                  decoration: BoxDecoration(
                    color: Theme.of(dialogContext).colorScheme.surfaceContainerHighest,
                    borderRadius: BorderRadius.circular(10),
                  ),
                  child: Text(
                    interaction.operationText,
                    style: const TextStyle(fontFamily: 'monospace', fontSize: 12.5),
                  ),
                ),
              ],
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(dialogContext).pop(false),
              child: const Text('Cancel'),
            ),
            FilledButton(
              key: const Key('high-risk-confirm'),
              style: FilledButton.styleFrom(
                backgroundColor: CrcPalette.of(dialogContext).dangerFill,
                foregroundColor: CrcPalette.of(dialogContext).onDanger,
              ),
              onPressed: () => Navigator.of(dialogContext).pop(true),
              child: const Text('Approve anyway'),
            ),
          ],
        ),
      );
      if (confirmed != true || !mounted) return;
    }
    try {
      await controller.respondInteraction(
        interaction.id,
        action,
        message: action == 'reject' || action == 'revise'
            ? _rejectController.text
            : null,
      );
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(
            action == 'approve'
                ? 'Approved once for this request'
                : action == 'revise'
                    ? 'Feedback sent to revise the plan'
                    : 'Request rejected',
          ),
        ),
      );
      Navigator.of(context).maybePop(true);
    } on ApiException catch (error) {
      if (!mounted) return;
      if (error.isUnauthorized) return;
      setState(() => _error = error.message);
    } catch (_) {
      if (!mounted) return;
      setState(() => _error = 'Could not send the decision. The request was not resolved.');
    }
  }

  Widget _decisionCard(
    BuildContext context,
    Interaction interaction, {
    required bool disabled,
    required bool busy,
    required bool expired,
    required String rejectLabel,
    required String approveLabel,
    required String expiredMessage,
    bool planMode = false,
  }) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final approveButton = FilledButton.icon(
      key: const Key('permission-approve-btn'),
      onPressed: disabled ? null : () => _respond(interaction, 'approve'),
      icon: busy
          ? const SizedBox(
              width: 16,
              height: 16,
              child: CircularProgressIndicator(strokeWidth: 2),
            )
          : const Icon(Icons.check),
      label: Text(approveLabel),
      style: FilledButton.styleFrom(minimumSize: const Size.fromHeight(48)),
    );
    final rejectButton = OutlinedButton.icon(
      key: const Key('permission-reject-btn'),
      onPressed: disabled ? null : () => _respond(interaction, 'reject'),
      icon: const Icon(Icons.block),
      label: Text(rejectLabel),
      style: OutlinedButton.styleFrom(
        minimumSize: const Size.fromHeight(48),
        foregroundColor: scheme.error,
        side: BorderSide(color: scheme.error.withValues(alpha: 0.5)),
      ),
    );
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              planMode ? 'Plan decision' : 'Decision',
              style: theme.textTheme.titleSmall
                  ?.copyWith(fontWeight: FontWeight.w700),
            ),
            const SizedBox(height: 6),
            Text(
              planMode
                  ? 'Approve the plan, send feedback to revise it, or reject it.'
                  : 'Approval applies only to this request. Persistent permission changes are not offered.',
              style: theme.textTheme.bodySmall
                  ?.copyWith(color: scheme.onSurfaceVariant),
            ),
            const SizedBox(height: 10),
            TextField(
              key: planMode
                  ? const Key('plan-feedback-message')
                  : const Key('permission-reject-message'),
              controller: _rejectController,
              enabled: !disabled,
              maxLines: 3,
              minLines: 2,
              maxLength: 2000,
              decoration: InputDecoration(
                labelText: planMode
                    ? 'Plan feedback (required to revise)'
                    : 'Explanation when rejecting (optional)',
                hintText: planMode
                    ? 'Tell Claude what to change; optional when rejecting'
                    : 'Sent to Claude if you reject',
                counterText: '',
              ),
            ),
            if (_error != null) ...[
              const SizedBox(height: 8),
              ErrorBanner(_error!),
            ],
            if (expired) ...[
              const SizedBox(height: 8),
              ErrorBanner(expiredMessage),
            ],
            const SizedBox(height: 12),
            if (planMode) ...[
              SizedBox(width: double.infinity, child: approveButton),
              const SizedBox(height: 10),
              Row(
                children: [
                  Expanded(child: rejectButton),
                  const SizedBox(width: 10),
                  Expanded(
                    child: FilledButton.tonalIcon(
                      key: const Key('plan-revise-btn'),
                      onPressed: disabled
                          ? null
                          : () => _respond(interaction, 'revise'),
                      icon: const Icon(Icons.edit_outlined),
                      label: const Text('Revise plan'),
                      style: FilledButton.styleFrom(
                        minimumSize: const Size.fromHeight(48),
                      ),
                    ),
                  ),
                ],
              ),
            ] else
              Row(
                children: [
                  Expanded(child: rejectButton),
                  const SizedBox(width: 10),
                  Expanded(child: approveButton),
                ],
              ),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final controller = AppScope.of(context);
    final interaction = controller.interactionById(widget.interactionId);
    if (interaction == null) {
      return Scaffold(
        appBar: AppBar(title: const Text('Permission request')),
        body: const EmptyState(
          icon: Icons.task_alt,
          title: 'Request no longer pending',
          message: 'It may have been approved, rejected, or expired elsewhere.',
        ),
      );
    }
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final busy = controller.respondingIds.contains(interaction.id);
    final expired = DateTime.now().isAfter(interaction.expiresAt);
    final disabled = busy || expired;
    final suggestions = interaction.permissionSuggestions;
    final sessionName = controller.sessionNameForInteraction(interaction);
    final showProject = interaction.project.isNotEmpty &&
        interaction.project != sessionName;

    return Scaffold(
      appBar: AppBar(
        title: Text(interaction.isQuestion ? 'Question from Claude' : 'Permission request'),
      ),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(16, 12, 16, 28),
        children: [
          Card(
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Expanded(
                        child: Text(
                          sessionName,
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                          style: theme.textTheme.titleMedium
                              ?.copyWith(fontWeight: FontWeight.w700),
                        ),
                      ),
                      InteractionStatusBadge(interaction.status),
                    ],
                  ),
                  if (showProject) ...[
                    const SizedBox(height: 2),
                    Text(
                      interaction.project,
                      style: theme.textTheme.bodyMedium
                          ?.copyWith(color: scheme.onSurfaceVariant),
                    ),
                  ],
                  const SizedBox(height: 10),
                  InfoRow('Session', interaction.sessionId, monospace: true),
                  InfoRow('Request', interaction.id, monospace: true),
                  Padding(
                    padding: const EdgeInsets.only(top: 4),
                    child: Row(
                      children: [
                        const SizedBox(
                          width: 118,
                          child: Text(
                            'Expires',
                            style: TextStyle(fontSize: 12),
                          ),
                        ),
                        CountdownText(
                          expiresAt: interaction.expiresAt,
                          style: TextStyle(
                            fontSize: 12,
                            color: expired ? scheme.error : scheme.onSurfaceVariant,
                          ),
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
          if (interaction.isQuestion)
            Padding(
              padding: const EdgeInsets.only(top: 12),
              child: QuestionForm(
                interaction: interaction,
                busy: busy,
                expired: expired,
                error: _error,
                onSubmit: (answers) async {
                  final messenger = ScaffoldMessenger.of(context);
                  final navigator = Navigator.of(context);
                  setState(() => _error = null);
                  try {
                    await controller.respondQuestion(interaction, answers);
                    if (!mounted) return;
                    messenger.showSnackBar(
                      const SnackBar(content: Text('Answer submitted')),
                    );
                    navigator.maybePop(true);
                  } on ApiException catch (error) {
                    if (!mounted) return;
                    if (error.isUnauthorized) return;
                    setState(() => _error = error.message);
                  } catch (_) {
                    if (!mounted) return;
                    setState(() => _error = 'Could not submit the answer.');
                  }
                },
              ),
            )
          else if (interaction.kind == 'plan') ...[
            const SizedBox(height: 12),
            Card(
              child: Padding(
                padding: const EdgeInsets.all(14),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Expanded(
                          child: Text(
                            'Plan for approval',
                            style: theme.textTheme.titleSmall
                                ?.copyWith(fontWeight: FontWeight.w700),
                          ),
                        ),
                        Container(
                          padding: const EdgeInsets.symmetric(
                              horizontal: 8, vertical: 3),
                          decoration: BoxDecoration(
                            color: scheme.tertiaryContainer,
                            borderRadius: BorderRadius.circular(6),
                          ),
                          child: Text(
                            interaction.toolName,
                            style: theme.textTheme.labelSmall?.copyWith(
                              fontFamily: 'monospace',
                              fontWeight: FontWeight.w700,
                              color: scheme.onTertiaryContainer,
                            ),
                          ),
                        ),
                      ],
                    ),
                    if (interaction.planFilePath.isNotEmpty) ...[
                      const SizedBox(height: 8),
                      InfoRow('Plan file', interaction.planFilePath, monospace: true),
                    ],
                    const SizedBox(height: 10),
                    MarkdownText(interaction.planText),
                  ],
                ),
              ),
            ),
            const SizedBox(height: 12),
            _decisionCard(
              context,
              interaction,
              disabled: disabled,
              busy: busy,
              expired: expired,
              rejectLabel: 'Reject plan',
              approveLabel: 'Approve plan',
              expiredMessage:
                  'This plan request expired. Claude Code falls back to its local plan prompt.',
              planMode: true,
            ),
          ] else ...[
            const SizedBox(height: 12),
            Card(
              child: Padding(
                padding: const EdgeInsets.all(14),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Text(
                          'Requested operation',
                          style: theme.textTheme.titleSmall
                              ?.copyWith(fontWeight: FontWeight.w700),
                        ),
                        const Spacer(),
                        Container(
                          padding: const EdgeInsets.symmetric(
                              horizontal: 8, vertical: 3),
                          decoration: BoxDecoration(
                            color: scheme.tertiaryContainer,
                            borderRadius: BorderRadius.circular(6),
                          ),
                          child: Text(
                            interaction.toolName,
                            style: theme.textTheme.labelSmall?.copyWith(
                              fontFamily: 'monospace',
                              fontWeight: FontWeight.w700,
                              color: scheme.onTertiaryContainer,
                            ),
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 8),
                    Text(interaction.summary, style: theme.textTheme.bodySmall),
                    const SizedBox(height: 8),
                    if (interaction.isHighRisk) ...[
                      StatusBadge(
                        label: 'HIGH-RISK COMMAND',
                        color: scheme.error,
                        icon: Icons.warning_amber_rounded,
                      ),
                      const SizedBox(height: 8),
                    ],
                    Container(
                      width: double.infinity,
                      padding: const EdgeInsets.all(12),
                      decoration: BoxDecoration(
                        color: scheme.surfaceContainerHighest
                            .withValues(alpha: 0.65),
                        borderRadius: BorderRadius.circular(10),
                      ),
                      child: SelectableText(
                        interaction.operationText,
                        style: theme.textTheme.bodySmall?.copyWith(
                          fontFamily: 'monospace',
                          fontSize: 13,
                          height: 1.4,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
            const SizedBox(height: 12),
            Card(
              child: ExpansionTile(
                title: Text(
                  'Original request details',
                  style: theme.textTheme.titleSmall
                      ?.copyWith(fontWeight: FontWeight.w600),
                ),
                childrenPadding: const EdgeInsets.fromLTRB(14, 0, 14, 14),
                children: [
                  Container(
                    width: double.infinity,
                    padding: const EdgeInsets.all(10),
                    decoration: BoxDecoration(
                      color: scheme.surfaceContainerHighest
                          .withValues(alpha: 0.55),
                      borderRadius: BorderRadius.circular(10),
                    ),
                    child: SelectableText(
                      const JsonEncoder.withIndent('  ')
                          .convert(interaction.toolInput),
                      style: theme.textTheme.bodySmall
                          ?.copyWith(fontFamily: 'monospace'),
                    ),
                  ),
                  if (suggestions != null && suggestions.isNotEmpty) ...[
                    const SizedBox(height: 10),
                    Align(
                      alignment: Alignment.centerLeft,
                      child: Text(
                        'Permission suggestions (${suggestions.length})',
                        style: theme.textTheme.labelMedium,
                      ),
                    ),
                    const SizedBox(height: 4),
                    Container(
                      width: double.infinity,
                      padding: const EdgeInsets.all(10),
                      decoration: BoxDecoration(
                        color: scheme.surfaceContainerHighest
                            .withValues(alpha: 0.55),
                        borderRadius: BorderRadius.circular(10),
                      ),
                      child: SelectableText(
                        const JsonEncoder.withIndent('  ').convert(suggestions),
                        style: theme.textTheme.bodySmall
                            ?.copyWith(fontFamily: 'monospace'),
                      ),
                    ),
                  ],
                ],
              ),
            ),
            const SizedBox(height: 12),
            _decisionCard(
              context,
              interaction,
              disabled: disabled,
              busy: busy,
              expired: expired,
              rejectLabel: 'Reject',
              approveLabel: 'Approve once',
              expiredMessage:
                  'This request expired. Claude Code falls back to its local permission prompt.',
            ),
          ],
        ],
      ),
    );
  }
}

class QuestionForm extends StatefulWidget {
  const QuestionForm({
    super.key,
    required this.interaction,
    required this.onSubmit,
    this.busy = false,
    this.expired = false,
    this.error,
  });

  final Interaction interaction;
  final Future<void> Function(Map<String, String> answers) onSubmit;
  final bool busy;
  final bool expired;
  final String? error;

  @override
  State<QuestionForm> createState() => _QuestionFormState();
}

class _QuestionFormState extends State<QuestionForm> {
  final Map<int, String> _single = {};
  final Map<int, Set<String>> _multi = {};
  final Map<int, TextEditingController> _custom = {};
  String? _validationError;

  @override
  void dispose() {
    for (final controller in _custom.values) {
      controller.dispose();
    }
    super.dispose();
  }

  TextEditingController _controllerFor(int index) {
    return _custom.putIfAbsent(index, TextEditingController.new);
  }

  String _answerFor(int index, QuestionData question) {
    final custom = _controllerFor(index).text.trim();
    if (custom.isNotEmpty) return custom;
    if (question.multiSelect) {
      final selected = _multi[index] ?? <String>{};
      final ordered = question.options
          .map((option) => option.label)
          .where(selected.contains)
          .join(', ');
      return ordered;
    }
    return _single[index] ?? '';
  }

  Future<void> _submit() async {
    final questions = widget.interaction.questions;
    final answers = <String, String>{};
    for (var index = 0; index < questions.length; index++) {
      final question = questions[index];
      final answer = _answerFor(index, question);
      if (answer.trim().isEmpty) {
        setState(() => _validationError = 'Please answer every question before submitting.');
        return;
      }
      answers[question.question] = answer.trim();
    }
    setState(() => _validationError = null);
    await widget.onSubmit(answers);
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final questions = widget.interaction.questions;
    final disabled = widget.busy || widget.expired;
    if (questions.isEmpty) {
      return const Card(
        child: Padding(
          padding: EdgeInsets.all(16),
          child: Text('This question payload has no supported questions.'),
        ),
      );
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (var index = 0; index < questions.length; index++)
          Padding(
            padding: const EdgeInsets.only(bottom: 12),
            child: Card(
              child: Padding(
                padding: const EdgeInsets.all(14),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    if (questions[index].header.isNotEmpty) ...[
                      Text(
                        questions[index].header.toUpperCase(),
                        style: theme.textTheme.labelSmall?.copyWith(
                          color: scheme.primary,
                          fontWeight: FontWeight.w700,
                          letterSpacing: 0.4,
                        ),
                      ),
                      const SizedBox(height: 4),
                    ],
                    Text(
                      questions[index].question,
                      style: theme.textTheme.titleSmall
                          ?.copyWith(fontWeight: FontWeight.w600),
                    ),
                    const SizedBox(height: 8),
                    if (questions[index].multiSelect)
                      Text(
                        'Select all that apply',
                        style: theme.textTheme.bodySmall
                            ?.copyWith(color: scheme.onSurfaceVariant),
                      ),
                    for (var optionIndex = 0;
                        optionIndex < questions[index].options.length;
                        optionIndex++)
                      _QuestionOptionTile(
                        key: Key('question-$index-option-$optionIndex'),
                        option: questions[index].options[optionIndex],
                        multiSelect: questions[index].multiSelect,
                        selected: questions[index].multiSelect
                            ? (_multi[index] ?? const <String>{})
                                .contains(questions[index].options[optionIndex].label)
                            : _single[index] ==
                                questions[index].options[optionIndex].label,
                        enabled: !disabled,
                        onTap: () {
                          final label = questions[index].options[optionIndex].label;
                          setState(() {
                            if (questions[index].multiSelect) {
                              final set = _multi.putIfAbsent(index, () => <String>{});
                              if (!set.add(label)) set.remove(label);
                            } else {
                              _single[index] = label;
                            }
                          });
                        },
                      ),
                    const SizedBox(height: 8),
                    TextField(
                      key: Key('question-$index-custom'),
                      controller: _controllerFor(index),
                      enabled: !disabled,
                      maxLines: 3,
                      minLines: 1,
                      decoration: InputDecoration(
                        labelText: questions[index].options.isEmpty
                            ? 'Your answer'
                            : 'Custom answer (optional)',
                        hintText: questions[index].options.isEmpty
                            ? 'Type a free-text answer'
                            : 'Overrides the selection above',
                      ),
                      onChanged: (_) => setState(() {}),
                    ),
                  ],
                ),
              ),
            ),
          ),
        if (_validationError != null) ...[
          ErrorBanner(_validationError!),
          const SizedBox(height: 8),
        ],
        if (widget.error != null) ...[
          ErrorBanner(widget.error!),
          const SizedBox(height: 8),
        ],
        FilledButton.icon(
          key: const Key('question-submit'),
          onPressed: disabled ? null : _submit,
          icon: widget.busy
              ? const SizedBox(
                  width: 16,
                  height: 16,
                  child: CircularProgressIndicator(strokeWidth: 2),
                )
              : const Icon(Icons.send),
          label: const Text('Submit answer'),
          style: FilledButton.styleFrom(minimumSize: const Size.fromHeight(48)),
        ),
      ],
    );
  }
}

class _QuestionOptionTile extends StatelessWidget {
  const _QuestionOptionTile({
    super.key,
    required this.option,
    required this.multiSelect,
    required this.selected,
    required this.enabled,
    required this.onTap,
  });

  final QuestionOption option;
  final bool multiSelect;
  final bool selected;
  final bool enabled;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final icon = multiSelect
        ? (selected ? Icons.check_box : Icons.check_box_outline_blank)
        : (selected ? Icons.radio_button_checked : Icons.radio_button_unchecked);
    return Padding(
      padding: const EdgeInsets.only(top: 6),
      child: Material(
        color: selected
            ? scheme.primaryContainer.withValues(alpha: 0.55)
            : scheme.surfaceContainerHighest.withValues(alpha: 0.4),
        borderRadius: BorderRadius.circular(10),
        child: InkWell(
          borderRadius: BorderRadius.circular(10),
          onTap: enabled ? onTap : null,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 9),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Icon(icon, size: 20, color: selected ? scheme.primary : scheme.onSurfaceVariant),
                const SizedBox(width: 8),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        option.label,
                        style: Theme.of(context)
                            .textTheme
                            .bodyMedium
                            ?.copyWith(fontWeight: FontWeight.w600),
                      ),
                      if (option.description.isNotEmpty)
                        Text(
                          option.description,
                          style: Theme.of(context).textTheme.bodySmall?.copyWith(
                                color: scheme.onSurfaceVariant,
                              ),
                        ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
