import 'package:flutter/painting.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:re_highlight/styles/atom-one-dark.dart';

import 'package:claude_remote_control/utils/syntax_highlight.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('detects common languages and highlights code into spans', () {
    expect(CodeSyntaxHighlighter.detectLanguage('{"a": 1}'), 'json');
    expect(CodeSyntaxHighlighter.detectLanguage('fn main() {\n  println!("hi");\n}'), 'rust');
    expect(CodeSyntaxHighlighter.detectLanguage("import 'package:flutter/material.dart';"), 'dart');
    expect(CodeSyntaxHighlighter.detectLanguage(r'$env:PATH; Write-Host "hi"'), 'powershell');
    expect(CodeSyntaxHighlighter.detectLanguage('cargo test -p parser'), 'bash');

    final highlighter = CodeSyntaxHighlighter(
      baseStyle: const TextStyle(fontFamily: 'monospace'),
      theme: atomOneDarkTheme,
    );
    final span = highlighter.format('fn main() {\n  let value = "hi";\n}');
    expect(span.toPlainText(), 'fn main() {\n  let value = "hi";\n}');
    expect(span.children, isNotEmpty);
    final plain = highlighter.format('{}');
    expect(plain.toPlainText(), '{}');
  });
}
