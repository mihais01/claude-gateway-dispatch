import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_markdown_plus/flutter_markdown_plus.dart';
import 'package:re_highlight/styles/atom-one-dark.dart';
import 'package:re_highlight/styles/atom-one-light.dart';

import '../models/models.dart';
import '../services/platform_links.dart';
import '../theme.dart';
import '../utils/format.dart';
import '../utils/syntax_highlight.dart';

Color sessionStateColor(BuildContext context, SessionState state) {
  final scheme = Theme.of(context).colorScheme;
  final palette = CrcPalette.of(context);
  return switch (state) {
    SessionState.running => scheme.primary,
    SessionState.waitingForPermission ||
    SessionState.waitingForUserInput ||
    SessionState.waitingForPlanApproval =>
      scheme.tertiary,
    SessionState.completed || SessionState.idle => palette.textSuccess,
    SessionState.failed ||
    SessionState.interrupted ||
    SessionState.disconnected =>
      palette.textDanger,
    _ => scheme.outline,
  };
}

Color promptStatusColor(BuildContext context, PromptStatus status) {
  final scheme = Theme.of(context).colorScheme;
  final palette = CrcPalette.of(context);
  return switch (status) {
    PromptStatus.queued || PromptStatus.sending => scheme.primary,
    PromptStatus.submitted || PromptStatus.deliveryUncertain => scheme.tertiary,
    PromptStatus.confirmed => palette.textSuccess,
    PromptStatus.failed => palette.textDanger,
  };
}

Color interactionStatusColor(BuildContext context, InteractionStatus status) {
  final scheme = Theme.of(context).colorScheme;
  final palette = CrcPalette.of(context);
  return switch (status) {
    InteractionStatus.pending => scheme.tertiary,
    InteractionStatus.approved => palette.textSuccess,
    InteractionStatus.rejected => palette.textDanger,
    _ => scheme.outline,
  };
}

class StatusBadge extends StatelessWidget {
  const StatusBadge({
    super.key,
    required this.label,
    required this.color,
    this.icon,
  });

  final String label;
  final Color color;
  final IconData? icon;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 4),
      decoration: BoxDecoration(
        color: color.withValues(alpha: 0.14),
        borderRadius: BorderRadius.circular(999),
        border: Border.all(color: color.withValues(alpha: 0.35)),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          if (icon != null) ...[
            Icon(icon, size: 13, color: color),
            const SizedBox(width: 4),
          ] else ...[
            Container(
              width: 6,
              height: 6,
              decoration: BoxDecoration(color: color, shape: BoxShape.circle),
            ),
            const SizedBox(width: 5),
          ],
          Text(
            label,
            style: Theme.of(context).textTheme.labelSmall?.copyWith(
                  color: color,
                  fontWeight: FontWeight.w700,
                  letterSpacing: 0.2,
                ),
          ),
        ],
      ),
    );
  }
}

class SessionStateBadge extends StatelessWidget {
  const SessionStateBadge(this.state, {super.key});
  final SessionState state;

  @override
  Widget build(BuildContext context) {
    return StatusBadge(
      label: state.label,
      color: sessionStateColor(context, state),
    );
  }
}

class PromptStatusBadge extends StatelessWidget {
  const PromptStatusBadge(this.status, {super.key});
  final PromptStatus status;

  @override
  Widget build(BuildContext context) {
    return StatusBadge(
      label: status.label,
      color: promptStatusColor(context, status),
    );
  }
}

class InteractionStatusBadge extends StatelessWidget {
  const InteractionStatusBadge(this.status, {super.key});
  final InteractionStatus status;

  @override
  Widget build(BuildContext context) {
    return StatusBadge(
      label: status.label,
      color: interactionStatusColor(context, status),
    );
  }
}

class ErrorBanner extends StatelessWidget {
  const ErrorBanner(this.message, {super.key});

  final String message;

  @override
  Widget build(BuildContext context) {
    final palette = CrcPalette.of(context);
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: palette.dangerBgOpaque,
        borderRadius: BorderRadius.circular(12),
        border: Border.all(color: palette.borderDanger),
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Icon(Icons.error_outline, size: 18, color: palette.textDanger),
          const SizedBox(width: 8),
          Expanded(
            child: Text(
              message,
              style: Theme.of(context)
                  .textTheme
                  .bodySmall
                  ?.copyWith(color: palette.textDanger),
            ),
          ),
        ],
      ),
    );
  }
}

class EmptyState extends StatelessWidget {
  const EmptyState({
    super.key,
    required this.icon,
    required this.title,
    this.message,
  });

  final IconData icon;
  final String title;
  final String? message;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Center(
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 32, vertical: 40),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(icon, size: 42, color: scheme.outline),
            const SizedBox(height: 12),
            Text(
              title,
              textAlign: TextAlign.center,
              style: Theme.of(context).textTheme.titleMedium,
            ),
            if (message != null) ...[
              const SizedBox(height: 6),
              Text(
                message!,
                textAlign: TextAlign.center,
                style: Theme.of(context)
                    .textTheme
                    .bodySmall
                    ?.copyWith(color: scheme.onSurfaceVariant),
              ),
            ],
          ],
        ),
      ),
    );
  }
}

class InfoRow extends StatelessWidget {
  const InfoRow(this.label, this.value, {super.key, this.monospace = false});
  final String label;
  final String value;
  final bool monospace;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 3),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          SizedBox(
            width: 118,
            child: Text(
              label,
              style: Theme.of(context)
                  .textTheme
                  .bodySmall
                  ?.copyWith(color: scheme.onSurfaceVariant),
            ),
          ),
          Expanded(
            child: SelectableText(
              value,
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                    fontFamily: monospace ? 'monospace' : null,
                  ),
            ),
          ),
        ],
      ),
    );
  }
}

class CountdownText extends StatefulWidget {
  const CountdownText({
    super.key,
    required this.expiresAt,
    this.prefix = '',
    this.style,
  });

  final DateTime expiresAt;
  final String prefix;
  final TextStyle? style;

  @override
  State<CountdownText> createState() => _CountdownTextState();
}

class _CountdownTextState extends State<CountdownText> {
  Timer? _timer;

  @override
  void initState() {
    super.initState();
    _timer = Timer.periodic(const Duration(seconds: 1), (_) {
      if (mounted) setState(() {});
    });
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final remaining = formatRemaining(widget.expiresAt);
    final expired = remaining == 'expired';
    final baseStyle = widget.style ?? Theme.of(context).textTheme.bodySmall;
    return Text(
      '${widget.prefix}$remaining',
      style: baseStyle?.copyWith(
        color: expired
            ? Theme.of(context).colorScheme.error
            : baseStyle.color,
        fontFeatures: const [FontFeature.tabularFigures()],
      ),
    );
  }
}

class MarkdownText extends StatefulWidget {
  const MarkdownText(this.data, {super.key, this.selectable = true});

  final String data;
  final bool selectable;

  @override
  State<MarkdownText> createState() => _MarkdownTextState();
}

class _MarkdownTextState extends State<MarkdownText> {
  Brightness? _styleBrightness;
  MarkdownStyleSheet? _styleSheet;
  CodeSyntaxHighlighter? _highlighter;

  Future<void> _openLink(BuildContext context, String? href) async {
    final value = href?.trim() ?? '';
    if (!PlatformLinks.isAllowedUrl(value)) {
      _showLinkMessage(context, 'Unsupported link');
      return;
    }
    try {
      final opened = await PlatformLinks.instance.openUrl(value);
      if (!opened && context.mounted) {
        _showLinkMessage(context, 'No app can open this link');
      }
    } catch (_) {
      if (context.mounted) _showLinkMessage(context, 'Could not open link');
    }
  }

  void _showLinkMessage(BuildContext context, String message) {
    final messenger = ScaffoldMessenger.maybeOf(context);
    if (messenger == null) return;
    messenger.hideCurrentSnackBar();
    messenger.showSnackBar(SnackBar(content: Text(message)));
  }

  void _ensureStyle(BuildContext context, ThemeData theme, CrcPalette palette) {
    if (_styleSheet != null && _styleBrightness == theme.brightness) return;
    final baseStyle = theme.textTheme.bodyMedium ?? const TextStyle();
    final codeStyle = baseStyle.copyWith(
      fontFamily: 'monospace',
      backgroundColor: theme.colorScheme.surfaceContainerHighest,
      fontSize: 13,
      color: theme.brightness == Brightness.dark
          ? const Color(0xFFABB2BF)
          : const Color(0xFF383A42),
    );
    _highlighter = CodeSyntaxHighlighter(
      baseStyle: codeStyle,
      theme: theme.brightness == Brightness.dark
          ? atomOneDarkTheme
          : atomOneLightTheme,
    );
    _styleSheet = MarkdownStyleSheet.fromTheme(theme).copyWith(
      p: baseStyle,
      a: baseStyle.copyWith(
        color: palette.accent,
        decoration: TextDecoration.underline,
        decorationColor: palette.accent,
      ),
      code: codeStyle,
      codeblockDecoration: BoxDecoration(
        color: theme.colorScheme.surfaceContainerHighest,
        borderRadius: BorderRadius.circular(10),
      ),
      blockquoteDecoration: BoxDecoration(
        color: theme.colorScheme.surfaceContainerHighest.withValues(alpha: 0.5),
        borderRadius: BorderRadius.circular(8),
      ),
    );
    _styleBrightness = theme.brightness;
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final palette = CrcPalette.of(context);
    _ensureStyle(context, theme, palette);
    return MarkdownBody(
      data: widget.data,
      selectable: widget.selectable,
      syntaxHighlighter: _highlighter,
      onTapLink: (_, href, _) => unawaited(_openLink(context, href)),
      styleSheet: _styleSheet!,
    );
  }
}

class SectionHeader extends StatelessWidget {
  const SectionHeader(this.title, {super.key, this.trailing});

  final String title;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(4, 18, 4, 8),
      child: Row(
        children: [
          Expanded(
            child: Text(
              title,
              style: Theme.of(context)
                  .textTheme
                  .titleSmall
                  ?.copyWith(fontWeight: FontWeight.w700),
            ),
          ),
          ?trailing,
        ],
      ),
    );
  }
}
