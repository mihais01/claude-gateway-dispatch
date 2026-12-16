import 'package:flutter/painting.dart';
import 'package:flutter_markdown_plus/flutter_markdown_plus.dart';
import 'package:re_highlight/languages/bash.dart';
import 'package:re_highlight/languages/dart.dart';
import 'package:re_highlight/languages/javascript.dart';
import 'package:re_highlight/languages/json.dart';
import 'package:re_highlight/languages/powershell.dart';
import 'package:re_highlight/languages/python.dart';
import 'package:re_highlight/languages/rust.dart';
import 'package:re_highlight/languages/typescript.dart';
import 'package:re_highlight/languages/yaml.dart';
import 'package:re_highlight/re_highlight.dart';

/// Lightweight syntax highlighting for Markdown code blocks.
class CodeSyntaxHighlighter implements SyntaxHighlighter {
  CodeSyntaxHighlighter({
    required this.baseStyle,
    required this.theme,
  });

  final TextStyle baseStyle;
  final Map<String, TextStyle> theme;

  static const _languages = <String>[
    'bash',
    'json',
    'dart',
    'rust',
    'python',
    'powershell',
    'javascript',
    'typescript',
    'yaml',
  ];

  static final Highlight _highlight = _createHighlight();

  static Highlight _createHighlight() {
    final highlight = Highlight();
    highlight.registerLanguages({
      'bash': langBash,
      'json': langJson,
      'dart': langDart,
      'rust': langRust,
      'python': langPython,
      'powershell': langPowershell,
      'javascript': langJavascript,
      'typescript': langTypescript,
      'yaml': langYaml,
    });
    return highlight;
  }

  static String detectLanguage(String source) {
    final trimmed = source.trimLeft();
    if (trimmed.isEmpty) return 'bash';
    if (trimmed.startsWith('{') || trimmed.startsWith('[')) return 'json';
    if (RegExp(r'(^|\n)\s*(fn |use |let mut |impl |pub fn )').hasMatch(source)) {
      return 'rust';
    }
    if (RegExp(r"(^|\n)\s*(import 'package:|void main\(|final |const )")
        .hasMatch(source)) {
      return 'dart';
    }
    if (RegExp(r'(^|\n)\s*(Get-|Write-Host|\$env:|\$ErrorAction)')
        .hasMatch(source)) {
      return 'powershell';
    }
    if (RegExp(r'(^|\n)\s*(def |import [a-z_]+$|from [a-z_]+ import )',
            multiLine: true)
        .hasMatch(source)) {
      return 'python';
    }
    if (RegExp(r'(^|\n)\s*(#!|cargo |git |npm |pnpm |cd |ls |echo |curl |rm )')
        .hasMatch(source)) {
      return 'bash';
    }
    return 'bash';
  }

  @override
  TextSpan format(String source) {
    try {
      final language = detectLanguage(source);
      final HighlightResult result;
      if (_languages.contains(language)) {
        result = _highlight.highlight(code: source, language: language);
      } else {
        result = _highlight.highlightAuto(source, _languages);
      }
      final renderer = TextSpanRenderer(baseStyle, theme);
      result.render(renderer);
      return renderer.span ?? TextSpan(text: source, style: baseStyle);
    } catch (_) {
      return TextSpan(text: source, style: baseStyle);
    }
  }
}
