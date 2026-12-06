import 'package:flutter_test/flutter_test.dart';
import 'package:jagnar/app.dart';
import 'package:jagnar/theme.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  testWidgets('the shell has four tabs and each says what it will show', (tester) async {
    await tester.pumpWidget(const JagnarApp(coreVersion: '9.9.9'));
    expect(find.text('No computers yet'), findsOneWidget);
    for (final (tab, empty) in [
      ('Runs', 'No runs to show'),
      ('Inbox', 'Nothing needs you'),
      ('Chat', 'No chat open'),
      ('Machines', 'No computers yet'),
    ]) {
      await tester.tap(find.widgetWithText(NavigationDestination, tab));
      await tester.pumpAndSettle();
      expect(find.widgetWithText(AppBar, tab), findsOneWidget);
      expect(find.text(empty), findsOneWidget);
    }
  });

  testWidgets('About shows who makes Jagnar and the core version', (tester) async {
    await tester.pumpWidget(const JagnarApp(coreVersion: '9.9.9'));
    await tester.tap(find.byTooltip('About Jagnar'));
    await tester.pumpAndSettle();
    expect(find.text('Made by the Jagnar Team · jagnar.com'), findsOneWidget);
    expect(find.text('Core 9.9.9'), findsOneWidget);
  });

  testWidgets('follows the phone: dark and light use the design colours', (tester) async {
    for (final (brightness, colors) in [
      (Brightness.dark, JagnarColors.dark),
      (Brightness.light, JagnarColors.light),
    ]) {
      tester.platformDispatcher.platformBrightnessTestValue = brightness;
      await tester.pumpWidget(const JagnarApp(coreVersion: '9.9.9'));
      await tester.pumpAndSettle();
      final scaffold = tester.widget<Scaffold>(find.byType(Scaffold));
      final context = tester.element(find.byType(Scaffold));
      expect(Theme.of(context).scaffoldBackgroundColor, colors.background);
      expect(scaffold.backgroundColor, isNull);
    }
    tester.platformDispatcher.clearPlatformBrightnessTestValue();
  });
}
