import 'package:flutter_test/flutter_test.dart';
import 'package:jagnar/app.dart';
import 'package:jagnar/src/lock.dart';
import 'package:jagnar/src/machines.dart';
import 'package:jagnar/src/secrets.dart';
import 'package:jagnar/src/signin.dart';
import 'package:material_ui/material_ui.dart';

import 'secrets_test.dart' show readFake;

/// The phone's check, as the test says: whether it is set up, and what each ask answers (true when none is left).
class FakeCheck implements DeviceCheck {
  bool set = true;
  final answers = <bool>[];
  final asked = <String>[];

  @override
  Future<bool> available() async => set;

  @override
  Future<bool> check(String reason) async {
    asked.add(reason);
    return answers.isEmpty ? true : answers.removeAt(0);
  }
}

void main() {
  group('AppLock', () {
    late MemoryBackend store;
    late FakeCheck check;
    late DateTime clock;
    AppLock make() => AppLock(Secrets(store), check: check, now: () => clock);

    setUp(() {
      store = MemoryBackend();
      check = FakeCheck();
      clock = DateTime(2026, 12, 6, 12);
    });

    test('is off by default, and nothing is asked', () async {
      final l = make();
      await l.load();
      expect(l.loaded, isTrue);
      expect(l.onOpen, isFalse);
      expect(l.beforeRisky, isFalse);
      expect(l.locked, isFalse);
      expect(await l.confirmRisky('Push to GitHub'), isTrue);
      expect(check.asked, isEmpty);
    });

    test('turning it on asks first, is kept in the Keystore, and locks the next open', () async {
      final l = make();
      await l.load();
      check.answers.add(false);
      expect(await l.setOnOpen(true), 'Not changed: the fingerprint or PIN was not given.');
      expect(l.onOpen, isFalse);
      expect(store.items, isEmpty);

      expect(await l.setOnOpen(true), isNull);
      expect(l.onOpen, isTrue);
      expect(store.items, {'lock:open': 'on'});
      expect(l.locked, isFalse, reason: 'turning it on does not lock the app at once');

      final next = make();
      await next.load();
      expect(next.locked, isTrue);
      check.answers.add(false);
      expect(await next.unlock(), isFalse);
      expect(next.locked, isTrue);
      expect(await next.unlock(), isTrue);
      expect(next.locked, isFalse);
      expect(check.asked.last, 'Unlock Jagnar');

      expect(await next.setOnOpen(false), isNull);
      expect(store.items, isEmpty);
    });

    test('a phone without a screen lock cannot turn it on', () async {
      check.set = false;
      final l = make();
      await l.load();
      expect(await l.setOnOpen(true), contains('Set up a fingerprint or a screen lock'));
      expect(await l.setBeforeRisky(true), contains('Set up a fingerprint or a screen lock'));
      expect(l.onOpen || l.beforeRisky, isFalse);
      expect(check.asked, isEmpty);
    });

    test('the risky-action check asks only when it is on, and a refusal stops the action', () async {
      final l = make();
      await l.load();
      expect(await l.setBeforeRisky(true), isNull);
      expect(store.items, {'lock:risky': 'on'});
      expect(l.locked, isFalse, reason: 'the risky check alone never locks the app');
      check.answers.addAll([true, false]);
      expect(await l.confirmRisky('Push to GitHub'), isTrue);
      expect(await l.confirmRisky('Delete 3 files'), isFalse);
      expect(check.asked.sublist(check.asked.length - 2), ['Push to GitHub', 'Delete 3 files']);
      expect(await l.setBeforeRisky(false), isNull);
      final n = check.asked.length;
      expect(await l.confirmRisky('Make a release'), isTrue);
      expect(check.asked.length, n);
    });

    test('back after a minute or more away locks again; a short look away does not', () async {
      store.items['lock:open'] = 'on';
      final l = make();
      await l.load();
      await l.unlock();
      l.toBackground();
      clock = clock.add(const Duration(seconds: 30));
      l.toFront();
      expect(l.locked, isFalse);
      l.toBackground();
      clock = clock.add(AppLock.relockAfter);
      l.toFront();
      expect(l.locked, isTrue);
      await l.unlock();
      expect(l.locked, isFalse);
    });

    test('settings names go only under lock:', () {
      expect(() => Secrets(store).write('lock:', 'on'), throwsArgumentError);
      expect(() => Secrets(store).write('lockopen', 'on'), throwsArgumentError);
    });
  });

  group('the app with its lock', () {
    var clock = DateTime(2026, 12, 6, 12);
    Future<(FakeCheck, AppLock)> open(WidgetTester tester, {bool onOpen = false, bool load = true}) async {
      final store = MemoryBackend();
      if (onOpen) store.items['lock:open'] = 'on';
      final secrets = Secrets(store);
      final check = FakeCheck();
      final lock = AppLock(secrets, check: check, now: () => clock);
      await tester.pumpWidget(
        JagnarApp(
          coreVersion: '9.9.9',
          account: Account(secrets),
          machines: Machines(secrets, read: readFake),
          lock: lock,
        ),
      );
      if (load) {
        await lock.load();
        await tester.pumpAndSettle();
      }
      return (check, lock);
    }

    testWidgets('nothing shows until the lock is read', (tester) async {
      final (_, lock) = await open(tester, load: false);
      expect(find.byKey(const Key('lock-screen')), findsOneWidget);
      expect(find.text('Jagnar is locked'), findsNothing);
      expect(find.text('Machines'), findsNothing);
      await lock.load();
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('lock-screen')), findsNothing);
      expect(find.text('No computers yet'), findsOneWidget);
    });

    testWidgets('a locked app asks at once, and the Unlock button asks again', (tester) async {
      final store = MemoryBackend()..items['lock:open'] = 'on';
      final secrets = Secrets(store);
      final check = FakeCheck()..answers.add(false);
      final lock = AppLock(secrets, check: check);
      await tester.pumpWidget(
        JagnarApp(
          coreVersion: '9.9.9',
          account: Account(secrets),
          machines: Machines(secrets, read: readFake),
          lock: lock,
        ),
      );
      await lock.load();
      await tester.pumpAndSettle();
      expect(check.asked, ['Unlock Jagnar']);
      expect(find.text('Jagnar is locked'), findsOneWidget);
      expect(find.text('No computers yet'), findsNothing);
      await tester.tap(find.byKey(const Key('unlock')));
      await tester.pumpAndSettle();
      expect(check.asked.length, 2);
      expect(find.text('Jagnar is locked'), findsNothing);
      expect(find.text('No computers yet'), findsOneWidget);
    });

    testWidgets('back from the background after a while it is locked again, over every screen', (tester) async {
      final (check, lock) = await open(tester, onOpen: true);
      expect(lock.locked, isFalse, reason: 'the first ask unlocked it');
      expect(check.asked, ['Unlock Jagnar']);
      // A pushed screen (a sheet here) is hidden too while locked.
      await tester.tap(find.byKey(const Key('settings-button')));
      await tester.pumpAndSettle();
      expect(find.text('Lock when Jagnar opens'), findsOneWidget);

      void away(Duration d) {
        tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
        tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.hidden);
        tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.paused);
        clock = clock.add(d);
        tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.hidden);
        tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
        tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
      }

      away(const Duration(seconds: 20));
      await tester.pumpAndSettle();
      expect(lock.locked, isFalse, reason: 'too short away');
      expect(find.text('Lock when Jagnar opens'), findsOneWidget);

      check.answers.add(false);
      away(const Duration(minutes: 5));
      await tester.pumpAndSettle();
      expect(lock.locked, isTrue);
      expect(check.asked.length, 2, reason: 'asked at once on return');
      expect(find.text('Jagnar is locked'), findsOneWidget);
      expect(find.text('Lock when Jagnar opens'), findsNothing);
      await tester.tap(find.byKey(const Key('unlock')));
      await tester.pumpAndSettle();
      expect(find.text('Lock when Jagnar opens'), findsOneWidget, reason: 'the screen is as it was');
    });

    testWidgets('Settings turns the lock on after the check, and says why not when it fails', (tester) async {
      final (check, lock) = await open(tester);
      await tester.tap(find.byKey(const Key('settings-button')));
      await tester.pumpAndSettle();
      check.answers.add(false);
      await tester.tap(find.byKey(const Key('lock-on-open')));
      await tester.pumpAndSettle();
      expect(find.text('Not changed: the fingerprint or PIN was not given.'), findsOneWidget);
      expect(tester.widget<SwitchListTile>(find.byKey(const Key('lock-on-open'))).value, isFalse);
      await tester.tap(find.byKey(const Key('lock-before-risky')));
      await tester.pumpAndSettle();
      expect(lock.beforeRisky, isTrue);
      expect(tester.widget<SwitchListTile>(find.byKey(const Key('lock-before-risky'))).value, isTrue);
      expect(find.byKey(const Key('lock-why')), findsNothing);
      expect(check.asked, ['Lock Jagnar when it opens', 'Ask before risky actions']);
    });

    testWidgets('a screen asks before a risky action through the lock above it', (tester) async {
      final check = FakeCheck();
      final lock = AppLock(Secrets(MemoryBackend()..items['lock:risky'] = 'on'), check: check);
      await lock.load();
      bool? went;
      await tester.pumpWidget(
        MaterialApp(
          builder: (context, child) => LockGate(lock: lock, child: child!),
          home: Builder(
            builder: (context) => TextButton(
              onPressed: () async => went = await confirmRisky(context, 'Push to GitHub'),
              child: const Text('Push'),
            ),
          ),
        ),
      );
      check.answers.add(false);
      await tester.tap(find.text('Push'));
      await tester.pumpAndSettle();
      expect(went, isFalse);
      await tester.tap(find.text('Push'));
      await tester.pumpAndSettle();
      expect(went, isTrue);
      expect(check.asked, ['Push to GitHub', 'Push to GitHub']);
    });
  });
}
