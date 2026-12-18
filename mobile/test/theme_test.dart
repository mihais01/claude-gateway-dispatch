import 'package:claude_remote_control/theme.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('theme instances are cached to avoid rebuilding markdown/selection', () {
    expect(identical(CrcTheme.light(), CrcTheme.light()), isTrue);
    expect(identical(CrcTheme.dark(), CrcTheme.dark()), isTrue);
    expect(identical(CrcTheme.light(), CrcTheme.dark()), isFalse);
  });

  test('light theme uses Claude Desktop light tokens', () {
    final theme = CrcTheme.light();
    expect(theme.brightness, Brightness.light);
    expect(theme.scaffoldBackgroundColor, const Color(0xFFFFFFFF));
    expect(theme.colorScheme.surface, const Color(0xFFFFFFFF));
    expect(theme.colorScheme.primary, const Color(0xFF191919));
    expect(theme.colorScheme.onPrimary, const Color(0xFFFFFFFF));
    expect(theme.colorScheme.onSurface, const Color(0xE6000000));
    expect(theme.colorScheme.onSurfaceVariant, const Color(0x99000000));
    expect(theme.colorScheme.outlineVariant, const Color(0x14000000));
    expect(theme.colorScheme.error, const Color(0xFFA42528));
    expect(theme.colorScheme.tertiary, const Color(0xFF895902));
    expect(theme.colorScheme.errorContainer, const Color(0xFFFBE8E8));
    expect(theme.cardTheme.color, const Color(0xFFFFFFFF));
    expect(theme.navigationBarTheme.backgroundColor, const Color(0xFFFAFAFA));
    expect(theme.navigationBarTheme.indicatorColor, const Color(0x1A000000));
    expect(theme.inputDecorationTheme.fillColor, const Color(0xFFFFFFFF));
    expect(CrcPalette.light.brand, const Color(0xFFD97757));
    expect(CrcPalette.light.bubble, const Color(0xFFF2F2F2));
  });

  test('dark theme uses Claude Desktop dark tokens', () {
    final theme = CrcTheme.dark();
    expect(theme.brightness, Brightness.dark);
    expect(theme.scaffoldBackgroundColor, const Color(0xFF191919));
    expect(theme.colorScheme.surface, const Color(0xFF191919));
    expect(theme.colorScheme.primary, const Color(0xFFEFEFEF));
    expect(theme.colorScheme.onPrimary, const Color(0xFF191919));
    expect(theme.colorScheme.onSurface, const Color(0xEDFFFFFF));
    expect(theme.colorScheme.onSurfaceVariant, const Color(0x91FFFFFF));
    expect(theme.colorScheme.outlineVariant, const Color(0x0AFFFFFF));
    expect(theme.colorScheme.error, const Color(0xFFF49090));
    expect(theme.colorScheme.tertiary, const Color(0xFFE49C06));
    expect(theme.colorScheme.errorContainer, const Color(0xFF402020));
    expect(theme.cardTheme.color, const Color(0xFF1F1F1F));
    expect(theme.navigationBarTheme.backgroundColor, const Color(0xFF1F1F1F));
    expect(theme.navigationBarTheme.indicatorColor, const Color(0x26FFFFFF));
    expect(theme.inputDecorationTheme.fillColor, const Color(0xFF303030));
    expect(theme.dialogTheme.backgroundColor, const Color(0xFF303030));
    expect(CrcPalette.dark.bubble, const Color(0xFF252525));
    expect(CrcPalette.dark.successBgOpaque, const Color(0xFF18291A));
  });
}
