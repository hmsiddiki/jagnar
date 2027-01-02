// PLAN-ACCOUNT-DEVICES 8 on the phone: the account's devices in the Machines list with no pairing, this phone's code
// while it waits for a computer's Yes, and the card for a new device that this phone can say Yes or No to.

import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:jagnar/app.dart';
import 'package:jagnar/src/devices.dart';
import 'package:jagnar/src/machines.dart';
import 'package:jagnar/src/rust/api/devices.dart';
import 'package:jagnar/src/secrets.dart';
import 'package:jagnar/src/signin.dart';
import 'package:material_ui/material_ui.dart';

import 'links_test.dart' show FakeCore;
import 'secrets_test.dart' show fakeMachine, readFake;

AccountDevice device(String id, String name, {String kind = 'desktop', bool me = false}) {
  final opens = !me && kind != 'phone';
  return AccountDevice(
    id: id,
    name: name,
    system: '',
    kind: kind,
    online: true,
    seen: 0,
    isThis: me,
    machine: 'machine-$id',
    linkId: opens ? 'account:$id' : '',
    kept: opens
        ? jsonEncode({
            'account': {'device': id, 'relay': ''},
          })
        : '',
  );
}

AccountDevices seen({bool approved = true, String code = '123 456', List<DeviceAsk> ask = const []}) => AccountDevices(
  devices: [
    device('s-9', 'Test Phone', kind: 'phone', me: true),
    device('s-1', 'Office Mac'),
    device('s-2', 'Zorin'),
  ],
  approved: approved,
  code: code,
  ask: ask,
);

const zorinAsk = DeviceAsk(id: 's-3', name: 'Laptop', code: '654 321', signKey: 'sk3', sealKey: 'ek3');

void main() {
  test('an approved phone lists the computers it can open; a waiting one shows only its code', () async {
    var answer = seen();
    final d = YourDevices(look: () async => answer);
    await d.refresh();
    expect(d.approved, isTrue);
    expect(d.waitingCode, '');
    expect(d.machines.map((m) => m.id), ['account:s-1', 'account:s-2'], reason: 'not this phone, not other phones');
    expect(jsonDecode(d.machines.first.kept), {
      'account': {'device': 's-1', 'relay': ''},
    });

    answer = seen(approved: false, ask: [zorinAsk]);
    await d.refresh();
    expect(d.machines, isEmpty, reason: 'not approved: no computer is offered');
    expect(d.waitingCode, '123 456');
    expect(d.asks, isEmpty, reason: 'only an approved phone approves others');
  });

  test('signed out empties the list; offline keeps the last one', () async {
    Object? fail;
    final d = YourDevices(
      look: () async {
        if (fail != null) throw fail;
        return seen();
      },
    );
    await d.refresh();
    fail = 'The site could not be reached: timed out';
    await d.refresh();
    expect(d.machines, hasLength(2));
    expect(d.why, startsWith('The site could not be reached'));
    fail = 'Signed out by the site: token revoked';
    await d.refresh();
    expect(d.seen, isNull);
    expect(d.machines, isEmpty);
  });

  test(
    'the next start shows the computers of the last look before the site answers; signed out forgets them',
    () async {
      final s = Secrets(MemoryBackend());
      final before = YourDevices(look: () async => seen(), secrets: s);
      await before.refresh();
      await pumpEventQueue();

      // Poor internet at the next start: the look fails, the list is there.
      final d = YourDevices(look: () async => throw 'The site could not be reached: timed out', secrets: s);
      await d.showKept();
      expect(d.machines.map((m) => m.name), ['Office Mac', 'Zorin']);
      expect(d.machineIds, {'account:s-1': 'machine-s-1', 'account:s-2': 'machine-s-2'});
      await d.refresh();
      expect(d.machines, hasLength(2));
      expect(d.why, isNotNull);

      d.clear();
      await pumpEventQueue();
      final after = YourDevices(look: () async => seen(), secrets: s);
      await after.showKept();
      expect(after.machines, isEmpty);
    },
  );

  test('a look already done is not replaced by the kept list', () async {
    final s = Secrets(MemoryBackend());
    await YourDevices(look: () async => seen(), secrets: s).refresh();
    await pumpEventQueue();
    final d = YourDevices(look: () async => seen(approved: false), secrets: s);
    await d.refresh();
    await d.showKept();
    expect(d.machines, isEmpty);
    expect(d.waitingCode, '123 456');
  });

  testWidgets('a look that failed is made again soon while in front, not in the background', (tester) async {
    var looks = 0;
    var online = false;
    final d = YourDevices(
      look: () async {
        looks++;
        if (!online) throw 'The site could not be reached: timed out';
        return seen();
      },
    );
    d.keepLooking();
    await d.refresh();
    expect(d.machines, isEmpty);
    online = true;
    await tester.pump(lookAgain);
    await tester.pump();
    expect(d.machines, hasLength(2));
    expect(d.why, isNull);
    online = false;
    await d.refresh();
    d.toBackground();
    final n = looks;
    await tester.pump(lookAgain * 3);
    expect(looks, n);
    d.dispose();
  });

  testWidgets('a phone waiting for its approval looks again soon, and at the usual pace once approved', (tester) async {
    var looks = 0;
    var approvedNow = false;
    final d = YourDevices(
      look: () async {
        looks++;
        return seen(approved: approvedNow);
      },
    );
    d.keepLooking();
    await d.refresh();
    expect(d.waitingCode, '123 456');
    // A computer lets it in a few seconds after the sign-in (two-step passed, no card).
    approvedNow = true;
    await tester.pump(lookAgain);
    await tester.pump();
    expect(d.approved, isTrue);
    expect(d.machines, hasLength(2));
    final n = looks;
    await tester.pump(lookAgain * 3);
    expect(looks, n, reason: 'approved: no more quick looks');
    d.dispose();
  });

  test('your devices come first; one you also paired keeps its pairing; the rest are other people\'s', () async {
    final secrets = Secrets(MemoryBackend());
    final machines = Machines(secrets, read: readFake);
    await machines.keep(fakeMachine('m1', 'office mac'));
    await machines.keep(fakeMachine('m2', 'Client PC'));
    final d = YourDevices(look: () async => seen());
    await d.refresh();
    machines.setYours(d.machines, d.machineIds);
    // Same name, machine id not known yet: never matched by name.
    expect(machines.value.map((m) => m.id), ['account:s-1', 'account:s-2', 'm2', 'm1']);
    // The pairing's hello told the Mac's machine id: one entry, by its pairing for now.
    machines.noteMachineId('m1', 'machine-s-1');
    expect(machines.value.map((m) => m.id), ['m1', 'account:s-2', 'm2']);
    expect(machines.isYours('m1'), isTrue, reason: 'the same computer by machine id, reached by its pairing for now');
    expect(machines.isYours('account:s-2'), isTrue);
    expect(machines.isYours('m2'), isFalse);
    // An account device has no pairing to forget.
    await machines.forget(machines.value[1]);
    expect(machines.value, hasLength(3));
    machines.setYours(const []);
    expect(machines.value.map((m) => m.id), ['m2', 'm1']);
  });

  test('the device key and trust are names the secret store keeps, and go to the core at start', () async {
    final s = Secrets(MemoryBackend());
    await s.write('device:key', 'k');
    await s.write('device:trust', '{}');
    expect(await s.withPrefix(devicePrefix), {'device:key': 'k', 'device:trust': '{}'});
    expect(() => s.write('device:', 'x'), throwsArgumentError);
  });

  testWidgets('Machines shows your devices, other people\'s machines, the waiting code and a card to answer', (
    tester,
  ) async {
    final secrets = Secrets(MemoryBackend());
    final machines = Machines(secrets, read: readFake);
    await machines.keep(fakeMachine('m2', 'Client PC'));
    var answer = seen(approved: false);
    final answered = <(String, bool)>[];
    final d = YourDevices(
      look: () async => answer,
      answer: (sign, seal, yes) async {
        answered.add((sign, yes));
        return seen();
      },
    );
    final core = FakeCore();
    await tester.pumpWidget(
      JagnarApp(coreVersion: '9.9.9', account: Account(secrets), machines: machines, links: core.links(), devices: d),
    );
    await d.refresh();
    await tester.pump();
    // Waiting: the phone's code, and only the pairing (no header while there are no devices of yours).
    expect(find.byKey(const Key('device-waiting')), findsOneWidget);
    expect(find.textContaining('123 456'), findsOneWidget);
    expect(find.text('Client PC'), findsOneWidget);
    expect(find.text('Your devices'), findsNothing);

    // Approved, with a new device waiting for a Yes here.
    answer = seen(ask: [zorinAsk]);
    await d.refresh();
    await tester.pump();
    expect(find.byKey(const Key('device-waiting')), findsNothing);
    expect(find.text('Your devices'), findsOneWidget);
    expect(find.text("Other people's machines"), findsOneWidget);
    expect(
      tester.getTopLeft(find.text('Office Mac')).dy,
      lessThan(tester.getTopLeft(find.text("Other people's machines")).dy),
    );
    expect(
      tester.getTopLeft(find.text("Other people's machines")).dy,
      lessThan(tester.getTopLeft(find.text('Client PC')).dy),
    );
    expect(core.opened, containsAll(['account:s-1', 'account:s-2']), reason: 'your devices link with no pairing');
    expect(find.text('Laptop signed in. Let it reach your other machines?'), findsOneWidget);
    expect(find.textContaining('654 321'), findsOneWidget);
    await tester.tap(find.byKey(const Key('device-yes-s-3')));
    await tester.pump();
    expect(answered, [('sk3', true)]);
    expect(find.byKey(const Key('device-ask-s-3')), findsNothing);
  });
}
