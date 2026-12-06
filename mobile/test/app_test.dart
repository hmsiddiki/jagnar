import 'package:flutter_test/flutter_test.dart';
import 'package:jagnar/app.dart';
import 'package:jagnar/src/machines.dart';
import 'package:jagnar/src/rust/api/account.dart' show SignedIn;
import 'package:jagnar/src/secrets.dart';
import 'package:jagnar/src/signin.dart';
import 'package:jagnar/theme.dart';
import 'package:material_ui/material_ui.dart';

import 'links_test.dart' show fakeLinks;
import 'secrets_test.dart' show fakeMachine, readFake;

/// The app without the Rust core: the secrets in memory, kept pairings read by the test's own reader.
JagnarApp testApp({Account? account, Machines? machines}) {
  final secrets = Secrets(MemoryBackend());
  return JagnarApp(
    coreVersion: '9.9.9',
    account: account ?? Account(secrets),
    machines: machines ?? Machines(secrets, read: readFake),
    links: fakeLinks(),
  );
}

void main() {
  testWidgets('the shell has four tabs and each says what it will show', (tester) async {
    await tester.pumpWidget(testApp());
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
    await tester.pumpWidget(testApp());
    await tester.tap(find.byTooltip('About Jagnar'));
    await tester.pumpAndSettle();
    expect(find.text('Made by the Jagnar Team · jagnar.com'), findsOneWidget);
    expect(find.text('Core 9.9.9'), findsOneWidget);
  });

  testWidgets('follows the phone: dark and light use the design colours', (tester) async {
    for (final (brightness, colors) in [(Brightness.dark, JagnarColors.dark), (Brightness.light, JagnarColors.light)]) {
      tester.platformDispatcher.platformBrightnessTestValue = brightness;
      await tester.pumpWidget(testApp());
      await tester.pumpAndSettle();
      final scaffold = tester.widget<Scaffold>(find.byType(Scaffold));
      final context = tester.element(find.byType(Scaffold));
      expect(Theme.of(context).scaffoldBackgroundColor, colors.background);
      expect(scaffold.backgroundColor, isNull);
    }
    tester.platformDispatcher.clearPlatformBrightnessTestValue();
  });

  testWidgets('Machines lists the pairings kept on this phone', (tester) async {
    final secrets = Secrets(MemoryBackend());
    final machines = Machines(secrets, read: readFake);
    await machines.keep(fakeMachine('m2', 'Office Mac'));
    await machines.keep(fakeMachine('m1', 'build server'));
    await tester.pumpWidget(testApp(machines: machines));
    expect(find.text('No computers yet'), findsNothing);
    expect(find.text('build server'), findsOneWidget);
    expect(find.text('Office Mac'), findsOneWidget);
    // By name, whatever the case.
    expect(tester.getTopLeft(find.text('build server')).dy, lessThan(tester.getTopLeft(find.text('Office Mac')).dy));
  });

  testWidgets('the Account sheet offers the sign-in, then shows who is signed in', (tester) async {
    final account = Account(Secrets(MemoryBackend()));
    await tester.pumpWidget(testApp(account: account));
    await tester.tap(find.byKey(const Key('account-button')));
    await tester.pumpAndSettle();
    expect(find.text('Sign in with jagnar.com'), findsOneWidget);

    account.value = SignedInAs(
      SignedIn(site: 'https://jagnar.com', userId: '7', name: 'Test Owner', email: 'owner@example.com'),
    );
    await tester.pumpAndSettle();
    expect(find.text('Test Owner'), findsOneWidget);
    expect(find.text('owner@example.com'), findsOneWidget);
    expect(find.text('Sign out'), findsOneWidget);

    account.value = const SignedOut('Signed out by the site: revoked');
    await tester.pumpAndSettle();
    expect(find.text('Signed out by the site: revoked'), findsOneWidget);
    expect(find.text('Sign in with jagnar.com'), findsOneWidget);
  });
}
