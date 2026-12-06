import 'package:flutter_test/flutter_test.dart';
import 'package:jagnar/app.dart';
import 'package:jagnar/src/machines.dart';
import 'package:jagnar/src/rust/api/machines.dart' show PairLink, PairedMachine;
import 'package:jagnar/src/secrets.dart';
import 'package:jagnar/src/signin.dart';
import 'package:material_ui/material_ui.dart';

import 'links_test.dart' show fakeLinks;
import 'secrets_test.dart' show fakeMachine, readFake;

/// Reads a link the way the core does, for tests without it (the core's own reading has Rust tests).
PairLink readLinkFake(String text) {
  final t = text.trim();
  if (t.startsWith('jagnar://pair?')) {
    final q = Uri.parse(t.replaceFirst('jagnar://pair?', 'x:?')).queryParameters;
    return PairLink(relay: q['relay'] ?? '', code: q['code']!.toUpperCase());
  }
  if (t.contains('://')) throw 'This QR code is not a Jagnar pairing code.';
  if (t.replaceAll('-', '').length != 12) throw 'A pairing code has 12 letters and digits.';
  return PairLink(relay: '', code: t.toUpperCase());
}

/// A pairing attempt the fake core saw.
typedef Attempt = ({String relay, String code, String name, String phoneId});

/// The app with a fake core and a fake camera: a button per QR code to "show" it.
({Widget app, Machines machines, List<Attempt> attempts, List<String> refuse, Secrets secrets}) pairingApp() {
  final attempts = <Attempt>[];
  final refuse = <String>[];
  final secrets = Secrets(MemoryBackend());
  final machines = Machines(
    secrets,
    read: readFake,
    readLink: readLinkFake,
    pair: (relay, code, name, phoneId) async {
      attempts.add((relay: relay, code: code, name: name, phoneId: phoneId));
      if (refuse.isNotEmpty) throw refuse.removeAt(0);
      return fakeMachine('m-$code', 'Office Mac');
    },
  );
  final app = JagnarApp(
    coreVersion: '9.9.9',
    account: Account(secrets),
    machines: machines,
    links: fakeLinks(),
    scanner: (onCode) => Column(
      children: [
        TextButton(
          onPressed: () => onCode('jagnar://pair?code=K7QF-29MX-T4HD&relay=wss%3A%2F%2Frelay.example.org%3A8443'),
          child: const Text('show own-relay QR'),
        ),
        TextButton(onPressed: () => onCode('https://example.com/menu'), child: const Text('show other QR')),
      ],
    ),
  );
  return (app: app, machines: machines, attempts: attempts, refuse: refuse, secrets: secrets);
}

/// Presses Pair (scrolled into view first: the test window is smaller than a phone).
Future<void> pressPair(WidgetTester tester) async {
  await tester.ensureVisible(find.byKey(const Key('pair-button')));
  await tester.pumpAndSettle();
  await tester.tap(find.byKey(const Key('pair-button')));
}

Future<void> openPair(WidgetTester tester) async {
  await tester.tap(find.byKey(const Key('pair-a-computer')));
  await tester.pumpAndSettle();
  expect(find.text('Pair a computer'), findsWidgets);
}

void main() {
  testWidgets('a scanned QR code pairs through the relay it names, and the computer is listed', (tester) async {
    final t = pairingApp();
    await tester.pumpWidget(t.app);
    await openPair(tester);
    await tester.enterText(find.byKey(const Key('pair-name')), 'Kitchen phone');
    await tester.tap(find.text('show own-relay QR'));
    await tester.pumpAndSettle();

    expect(t.attempts.map((a) => (a.relay, a.code, a.name)), [
      ('wss://relay.example.org:8443', 'K7QF-29MX-T4HD', 'Kitchen phone'),
    ]);
    // The computer is told this phone's lasting account id, and the name is kept for the phone's row on jagnar.com.
    expect(t.attempts.single.phoneId, matches(RegExp(r'^ph-[0-9a-f]{24}$')));
    expect(t.attempts.single.phoneId, await tester.runAsync(t.secrets.phoneId));
    expect(await tester.runAsync(t.secrets.phoneName), 'Kitchen phone');
    expect(find.text('Paired with Office Mac.'), findsOneWidget);
    expect(t.machines.value.map((PairedMachine m) => m.id), ['m-K7QF-29MX-T4HD']);
    expect(find.text('Office Mac'), findsOneWidget, reason: 'back on Machines, listed');
  });

  testWidgets('a typed code pairs through Jagnar\'s relay; a refusal is said and it can be tried again', (
    tester,
  ) async {
    final t = pairingApp();
    t.refuse.add('This code was already used or has run out. Make a new one on the computer.');
    await tester.pumpWidget(t.app);
    await openPair(tester);
    await tester.enterText(find.byKey(const Key('pair-code')), 'abcd-efgh-jkmn');
    await pressPair(tester);
    await tester.pumpAndSettle();

    expect(find.text('This code was already used or has run out. Make a new one on the computer.'), findsOneWidget);
    expect(find.byKey(const Key('pair-button')), findsOneWidget, reason: 'still on the pairing screen');

    await pressPair(tester);
    await tester.pumpAndSettle();
    expect(t.attempts.map((a) => (a.relay, a.code, a.name)), [
      ('', 'ABCD-EFGH-JKMN', 'Android phone'),
      ('', 'ABCD-EFGH-JKMN', 'Android phone'),
    ]);
    expect(t.attempts.map((a) => a.phoneId).toSet(), hasLength(1), reason: 'one id for the phone, made once');
    expect(find.text('Paired with Office Mac.'), findsOneWidget);
  });

  testWidgets('another QR code, a short code or no phone name never reach the computer', (tester) async {
    final t = pairingApp();
    await tester.pumpWidget(t.app);
    await openPair(tester);

    await tester.tap(find.text('show other QR'));
    await tester.pumpAndSettle();
    expect(find.text('This QR code is not a Jagnar pairing code.'), findsOneWidget);

    await tester.enterText(find.byKey(const Key('pair-code')), 'ABCD');
    await pressPair(tester);
    await tester.pumpAndSettle();
    expect(find.text('A pairing code has 12 letters and digits.'), findsOneWidget);

    await tester.enterText(find.byKey(const Key('pair-code')), 'ABCD-EFGH-JKMN');
    await tester.enterText(find.byKey(const Key('pair-name')), '  ');
    await pressPair(tester);
    await tester.pumpAndSettle();
    expect(find.text('Give this phone a name: the computer lists it by that name.'), findsOneWidget);

    expect(t.attempts, isEmpty);
    expect(t.machines.value, isEmpty);
  });

  testWidgets('going back from pairing changes nothing', (tester) async {
    final t = pairingApp();
    await tester.pumpWidget(t.app);
    await openPair(tester);
    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(find.text('No computers yet'), findsOneWidget);
    expect(t.attempts, isEmpty);
  });
}
