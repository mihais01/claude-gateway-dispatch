import 'package:flutter/material.dart';

/// Claude Desktop CDS color tokens (base ramp + light/dark purpose mappings).
///
/// Values mirror the Claude Desktop 19.28495.1.0 theme:
/// - Light canvas `#ffffff`, sidebar `#fafafa`, popovers/cards `#ffffff`,
///   black/white primary fill `#191919`, neutral ink `rgba(0,0,0,.9/.6)`.
/// - Dark canvas `#191919`, sidebar/cards `#1f1f1f`, popovers/composer `#303030`,
///   message bubbles `#252525`, primary fill `#efefef`, light ink
///   `rgba(255,255,255,.93/.57)`.
/// Role accents follow the CDS mappings (blue accent, clay brand, red danger,
/// green success, yellow warning).
class CrcPalette {
  const CrcPalette({
    required this.isDark,
    required this.page,
    required this.sidebar,
    required this.surface1,
    required this.surface2,
    required this.surface3,
    required this.popover,
    required this.border,
    required this.borderStrong,
    required this.textPrimary,
    required this.textSecondary,
    required this.textPlaceholder,
    required this.textDisabled,
    required this.fillPrimary,
    required this.fillPrimaryHover,
    required this.onPrimary,
    required this.fillSecondary,
    required this.fillSecondaryHover,
    required this.ghostHover,
    required this.ghostSelected,
    required this.fillField,
    required this.fillDisabled,
    required this.brand,
    required this.brandEmphasized,
    required this.onBrand,
    required this.accent,
    required this.textAccent,
    required this.bgAccent,
    required this.borderAccent,
    required this.successFill,
    required this.textSuccess,
    required this.bgSuccess,
    required this.borderSuccess,
    required this.successBgOpaque,
    required this.dangerFill,
    required this.dangerFillHover,
    required this.textDanger,
    required this.bgDanger,
    required this.borderDanger,
    required this.dangerBgOpaque,
    required this.onDanger,
    required this.warningFill,
    required this.warningFillHover,
    required this.textWarning,
    required this.onWarning,
    required this.bgWarning,
    required this.borderWarning,
    required this.warningBgOpaque,
    required this.bubble,
    required this.codeBg,
  });

  final bool isDark;
  final Color page;
  final Color sidebar;
  final Color surface1;
  final Color surface2;
  final Color surface3;
  final Color popover;
  final Color border;
  final Color borderStrong;
  final Color textPrimary;
  final Color textSecondary;
  final Color textPlaceholder;
  final Color textDisabled;
  final Color fillPrimary;
  final Color fillPrimaryHover;
  final Color onPrimary;
  final Color fillSecondary;
  final Color fillSecondaryHover;
  final Color ghostHover;
  final Color ghostSelected;
  final Color fillField;
  final Color fillDisabled;
  final Color brand;
  final Color brandEmphasized;
  final Color onBrand;
  final Color accent;
  final Color textAccent;
  final Color bgAccent;
  final Color borderAccent;
  final Color successFill;
  final Color textSuccess;
  final Color bgSuccess;
  final Color borderSuccess;
  final Color successBgOpaque;
  final Color dangerFill;
  final Color dangerFillHover;
  final Color textDanger;
  final Color bgDanger;
  final Color borderDanger;
  final Color dangerBgOpaque;
  final Color onDanger;
  final Color warningFill;
  final Color warningFillHover;
  final Color textWarning;
  final Color onWarning;
  final Color bgWarning;
  final Color borderWarning;
  final Color warningBgOpaque;
  final Color bubble;
  final Color codeBg;

  static CrcPalette forBrightness(Brightness brightness) =>
      brightness == Brightness.dark ? dark : light;

  static CrcPalette of(BuildContext context) =>
      forBrightness(Theme.of(context).brightness);

  static const light = CrcPalette(
    isDark: false,
    page: Color(0xFFFFFFFF),
    sidebar: Color(0xFFFAFAFA),
    surface1: Color(0xFFFFFFFF),
    surface2: Color(0xFFFFFFFF),
    surface3: Color(0xFFFFFFFF),
    popover: Color(0xFFFFFFFF),
    border: Color(0x14000000),
    borderStrong: Color(0x330B0B0B),
    textPrimary: Color(0xE6000000),
    textSecondary: Color(0x99000000),
    textPlaceholder: Color(0x89000000),
    textDisabled: Color(0x590B0B0B),
    fillPrimary: Color(0xFF191919),
    fillPrimaryHover: Color(0xFF3C3C3C),
    onPrimary: Color(0xFFFFFFFF),
    fillSecondary: Color(0x0D000000),
    fillSecondaryHover: Color(0x13000000),
    ghostHover: Color(0x0D000000),
    ghostSelected: Color(0x1A000000),
    fillField: Color(0x0D0B0B0B),
    fillDisabled: Color(0x06000000),
    brand: Color(0xFFD97757),
    brandEmphasized: Color(0xFFBA5B3C),
    onBrand: Color(0xFFFFFFFF),
    accent: Color(0xFF257DE0),
    textAccent: Color(0xFF1757AC),
    bgAccent: Color(0x1F257DE0),
    borderAccent: Color(0x39257DE0),
    successFill: Color(0xFF10A122),
    textSuccess: Color(0xFF006C10),
    bgSuccess: Color(0x2410A122),
    borderSuccess: Color(0x4110A122),
    successBgOpaque: Color(0xFFDEF2E0),
    dangerFill: Color(0xFFC83839),
    dangerFillHover: Color(0xFFA42528),
    textDanger: Color(0xFFA42528),
    bgDanger: Color(0x1FDC3C3D),
    borderDanger: Color(0x39DC3C3D),
    dangerBgOpaque: Color(0xFFFBE8E8),
    onDanger: Color(0xFFFFFFFF),
    warningFill: Color(0xFFFBB315),
    warningFillHover: Color(0xFFE49C06),
    textWarning: Color(0xFF895902),
    onWarning: Color(0xFF442800),
    bgWarning: Color(0x1FFBB315),
    borderWarning: Color(0x4AFBB315),
    warningBgOpaque: Color(0xFFFFF6E3),
    bubble: Color(0xFFF2F2F2),
    codeBg: Color(0xFFF3F3F3),
  );

  static const dark = CrcPalette(
    isDark: true,
    page: Color(0xFF191919),
    sidebar: Color(0xFF1F1F1F),
    surface1: Color(0xFF191919),
    surface2: Color(0xFF1F1F1F),
    surface3: Color(0xFF1F1F1F),
    popover: Color(0xFF303030),
    border: Color(0x0AFFFFFF),
    borderStrong: Color(0x33FFFFFF),
    textPrimary: Color(0xEDFFFFFF),
    textSecondary: Color(0x91FFFFFF),
    textPlaceholder: Color(0x74FFFFFF),
    textDisabled: Color(0x59FFFFFF),
    fillPrimary: Color(0xFFEFEFEF),
    fillPrimaryHover: Color(0xFFD7D7D7),
    onPrimary: Color(0xFF191919),
    fillSecondary: Color(0x26FFFFFF),
    fillSecondaryHover: Color(0x37FFFFFF),
    ghostHover: Color(0x13FFFFFF),
    ghostSelected: Color(0x26FFFFFF),
    fillField: Color(0x0DFFFFFF),
    fillDisabled: Color(0x0DFFFFFF),
    brand: Color(0xFFD97757),
    brandEmphasized: Color(0xFFBA5B3C),
    onBrand: Color(0xFFFFFFFF),
    accent: Color(0xFF257DE0),
    textAccent: Color(0xFF6AABF1),
    bgAccent: Color(0x1F257DE0),
    borderAccent: Color(0x39257DE0),
    successFill: Color(0xFF10A122),
    textSuccess: Color(0xFF53C556),
    bgSuccess: Color(0x1F10A122),
    borderSuccess: Color(0x3810A122),
    successBgOpaque: Color(0xFF18291A),
    dangerFill: Color(0xFFDC3C3D),
    dangerFillHover: Color(0xFFC83839),
    textDanger: Color(0xFFF49090),
    bgDanger: Color(0x33DC3C3D),
    borderDanger: Color(0x38DC3C3D),
    dangerBgOpaque: Color(0xFF402020),
    onDanger: Color(0xFFFFFFFF),
    warningFill: Color(0xFFFBB315),
    warningFillHover: Color(0xFFE49C06),
    textWarning: Color(0xFFE49C06),
    onWarning: Color(0xFF442800),
    bgWarning: Color(0x14FBB315),
    borderWarning: Color(0x27FBB315),
    warningBgOpaque: Color(0xFF2B2519),
    bubble: Color(0xFF252525),
    codeBg: Color(0xFF252525),
  );
}

class CrcTheme {
  static final ThemeData _light = _build(CrcPalette.light);
  static final ThemeData _dark = _build(CrcPalette.dark);

  static ThemeData light() => _light;
  static ThemeData dark() => _dark;

  static ThemeData _build(CrcPalette p) {
    final brightness = p.isDark ? Brightness.dark : Brightness.light;
    final scheme = ColorScheme(
      brightness: brightness,
      primary: p.fillPrimary,
      onPrimary: p.onPrimary,
      primaryContainer: p.ghostSelected,
      onPrimaryContainer: p.textPrimary,
      secondary: p.brandEmphasized,
      onSecondary: p.onBrand,
      secondaryContainer: p.ghostSelected,
      onSecondaryContainer: p.textPrimary,
      tertiary: p.textWarning,
      onTertiary: p.onWarning,
      tertiaryContainer: p.warningBgOpaque,
      onTertiaryContainer: p.textWarning,
      error: p.textDanger,
      onError: p.isDark ? p.page : p.onDanger,
      errorContainer: p.dangerBgOpaque,
      onErrorContainer: p.textDanger,
      surface: p.page,
      onSurface: p.textPrimary,
      onSurfaceVariant: p.textSecondary,
      outline: p.borderStrong,
      outlineVariant: p.border,
      shadow: Colors.black,
      scrim: Colors.black,
      surfaceContainerLowest: p.surface1,
      surfaceContainerLow: p.surface2,
      surfaceContainer: p.surface2,
      surfaceContainerHigh: p.surface2,
      surfaceContainerHighest: p.codeBg,
    );
    final base = ThemeData(
      useMaterial3: true,
      brightness: brightness,
      colorScheme: scheme,
      scaffoldBackgroundColor: p.page,
      canvasColor: p.page,
      visualDensity: VisualDensity.standard,
    );
    return base.copyWith(
      appBarTheme: AppBarTheme(
        backgroundColor: p.page,
        foregroundColor: p.textPrimary,
        surfaceTintColor: Colors.transparent,
        elevation: 0,
        scrolledUnderElevation: 0,
        centerTitle: false,
      ),
      cardTheme: CardThemeData(
        elevation: 0,
        color: p.surface2,
        surfaceTintColor: Colors.transparent,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(16),
          side: BorderSide(color: p.border),
        ),
        margin: EdgeInsets.zero,
      ),
      inputDecorationTheme: InputDecorationTheme(
        filled: true,
        fillColor: p.popover,
        hintStyle: TextStyle(color: p.textPlaceholder),
        labelStyle: TextStyle(color: p.textSecondary),
        border: OutlineInputBorder(
          borderRadius: BorderRadius.circular(12),
          borderSide: BorderSide(color: p.border),
        ),
        enabledBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(12),
          borderSide: BorderSide(color: p.border),
        ),
        focusedBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(12),
          borderSide: BorderSide(color: p.accent, width: 1.5),
        ),
        contentPadding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
      ),
      navigationBarTheme: NavigationBarThemeData(
        backgroundColor: p.sidebar,
        surfaceTintColor: Colors.transparent,
        indicatorColor: p.ghostSelected,
        labelTextStyle: WidgetStateProperty.resolveWith((states) {
          final selected = states.contains(WidgetState.selected);
          return TextStyle(
            fontSize: 12,
            fontWeight: selected ? FontWeight.w600 : FontWeight.w500,
            color: selected ? p.textPrimary : p.textSecondary,
          );
        }),
        iconTheme: WidgetStateProperty.resolveWith((states) {
          final selected = states.contains(WidgetState.selected);
          return IconThemeData(color: selected ? p.textPrimary : p.textSecondary);
        }),
      ),
      dividerTheme: DividerThemeData(color: p.border, space: 1),
      dialogTheme: DialogThemeData(
        backgroundColor: p.popover,
        surfaceTintColor: Colors.transparent,
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(16)),
      ),
      bottomSheetTheme: BottomSheetThemeData(
        backgroundColor: p.popover,
        modalBackgroundColor: p.popover,
        surfaceTintColor: Colors.transparent,
        shape: const RoundedRectangleBorder(
          borderRadius: BorderRadius.vertical(top: Radius.circular(16)),
        ),
      ),
      snackBarTheme: SnackBarThemeData(
        behavior: SnackBarBehavior.floating,
        backgroundColor: p.isDark ? p.popover : p.fillPrimary,
        contentTextStyle: TextStyle(color: p.isDark ? p.textPrimary : p.onPrimary),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
      ),
      segmentedButtonTheme: SegmentedButtonThemeData(
        style: ButtonStyle(
          side: WidgetStatePropertyAll(BorderSide(color: p.border)),
          backgroundColor: WidgetStateProperty.resolveWith(
            (states) => states.contains(WidgetState.selected)
                ? p.ghostSelected
                : Colors.transparent,
          ),
          foregroundColor: WidgetStateProperty.resolveWith(
            (states) => states.contains(WidgetState.selected)
                ? p.textPrimary
                : p.textSecondary,
          ),
        ),
      ),
    );
  }
}
