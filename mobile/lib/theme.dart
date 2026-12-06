// The phone's colours, type and spacing: docs/DESIGN.md, "Phone" (change them there first, then here).

import 'package:material_ui/material_ui.dart';

/// One set of colours (dark as the desktop, light for phones set to light).
class JagnarColors {
  const JagnarColors({
    required this.background,
    required this.panel,
    required this.raised,
    required this.border,
    required this.text,
    required this.textSecondary,
    required this.textMuted,
    required this.accent,
  });

  final Color background;
  final Color panel;
  final Color raised;
  final Color border;
  final Color text;
  final Color textSecondary;
  final Color textMuted;
  final Color accent;

  static const dark = JagnarColors(
    background: Color(0xFF141416),
    panel: Color(0xFF1C1C1F),
    raised: Color(0xFF232327),
    border: Color(0xFF2C2C31),
    text: Color(0xFFECECEF),
    textSecondary: Color(0xFF9B9BA3),
    textMuted: Color(0xFF6B6B73),
    accent: Color(0xFF4F8CFF),
  );

  static const light = JagnarColors(
    background: Color(0xFFF6F6F8),
    panel: Color(0xFFFFFFFF),
    raised: Color(0xFFEEEEF2),
    border: Color(0xFFDCDCE2),
    text: Color(0xFF18181B),
    textSecondary: Color(0xFF5C5C66),
    textMuted: Color(0xFF8A8A94),
    accent: Color(0xFF2F6FE8),
  );
}

/// Status colours, the same in both themes.
class StatusColors {
  static const running = Color(0xFF4F8CFF);
  static const waiting = Color(0xFFE5B84B);
  static const done = Color(0xFF4CC38A);
  static const failed = Color(0xFFE5604B);
}

/// Spacing on a 4 px grid; radii.
class Space {
  static const s1 = 4.0;
  static const s2 = 8.0;
  static const s3 = 12.0;
  static const s4 = 16.0;
  static const s6 = 24.0;
  static const s8 = 32.0;
  static const edge = s4;
  static const cardRadius = 12.0;
  static const inputRadius = 10.0;
  static const buttonRadius = 10.0;
  static const sheetRadius = 16.0;
}

ThemeData jagnarTheme(Brightness brightness) {
  final c = brightness == Brightness.dark ? JagnarColors.dark : JagnarColors.light;
  final scheme = ColorScheme(
    brightness: brightness,
    primary: c.accent,
    onPrimary: Colors.white,
    secondary: c.accent,
    onSecondary: Colors.white,
    error: StatusColors.failed,
    onError: Colors.white,
    surface: c.background,
    onSurface: c.text,
    onSurfaceVariant: c.textSecondary,
    surfaceContainerLowest: c.background,
    surfaceContainerLow: c.panel,
    surfaceContainer: c.panel,
    surfaceContainerHigh: c.raised,
    surfaceContainerHighest: c.raised,
    outline: c.border,
    outlineVariant: c.border,
  );
  final text = TextTheme(
    titleLarge: TextStyle(fontSize: 20, fontWeight: FontWeight.w600, color: c.text),
    titleMedium: TextStyle(fontSize: 16, fontWeight: FontWeight.w600, color: c.text),
    bodyLarge: TextStyle(fontSize: 15, color: c.text),
    bodyMedium: TextStyle(fontSize: 15, color: c.text),
    bodySmall: TextStyle(fontSize: 13, color: c.textSecondary),
    labelSmall: TextStyle(
      fontSize: 12,
      letterSpacing: 1.0,
      fontWeight: FontWeight.w600,
      color: c.textMuted,
    ),
  );
  final buttonShape = RoundedRectangleBorder(
    borderRadius: BorderRadius.circular(Space.buttonRadius),
  );
  return ThemeData(
    useMaterial3: true,
    brightness: brightness,
    colorScheme: scheme,
    scaffoldBackgroundColor: c.background,
    textTheme: text,
    dividerColor: c.border,
    appBarTheme: AppBarTheme(
      backgroundColor: c.background,
      foregroundColor: c.text,
      elevation: 0,
      scrolledUnderElevation: 0,
      titleTextStyle: text.titleLarge,
    ),
    navigationBarTheme: NavigationBarThemeData(
      backgroundColor: c.panel,
      indicatorColor: c.raised,
      height: 64,
    ),
    cardTheme: CardThemeData(
      color: c.panel,
      elevation: 0,
      margin: EdgeInsets.zero,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(Space.cardRadius),
        side: BorderSide(color: c.border),
      ),
    ),
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(
        minimumSize: const Size(48, 48),
        shape: buttonShape,
      ),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: OutlinedButton.styleFrom(
        minimumSize: const Size(48, 48),
        shape: buttonShape,
        side: BorderSide(color: c.border),
      ),
    ),
    inputDecorationTheme: InputDecorationTheme(
      filled: true,
      fillColor: c.panel,
      border: OutlineInputBorder(
        borderRadius: BorderRadius.circular(Space.inputRadius),
        borderSide: BorderSide(color: c.border),
      ),
      enabledBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(Space.inputRadius),
        borderSide: BorderSide(color: c.border),
      ),
    ),
    bottomSheetTheme: BottomSheetThemeData(
      backgroundColor: c.panel,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(Space.sheetRadius)),
      ),
    ),
  );
}
