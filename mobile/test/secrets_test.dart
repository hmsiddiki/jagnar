import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:jagnar/src/machines.dart';
import 'package:jagnar/src/rust/api/machines.dart';
import 'package:jagnar/src/secrets.dart';

/// A pairing as the core hands it over (the kept text is what the core writes: JSON with the key).
PairedMachine fakeMachine(String id, String name) => PairedMachine(
  id: id,
  name: name,
  relay: '',
  keptName: 'machine:$id',
  kept: jsonEncode({'relay': '', 'master_id': id, 'master_name': name, 'pairing': 'p-$id', 'key': 'a2V5'}),
);

/// Reads a kept pairing the way the core does, for tests without it.
PairedMachine readFake(String kept) {
  final j = jsonDecode(kept) as Map<String, dynamic>;
  if ((j['key'] as String? ?? '').isEmpty) throw 'This kept pairing is not whole.';
  return fakeMachine(j['master_id'] as String, j['master_name'] as String);
}

void main() {
  group('the secret store', () {
    test('stores, reads back and deletes', () async {
      final b = MemoryBackend();
      final s = Secrets(b);
      await s.write('machine:m1', 'secret one');
      expect(await s.read('machine:m1'), 'secret one');
      await s.write('machine:m1', 'secret two');
      expect(await s.read('machine:m1'), 'secret two', reason: 'a write replaces');
      await s.delete('machine:m1');
      expect(await s.read('machine:m1'), isNull);
      expect(b.items, isEmpty);
    });

    test('a missing name reads as nothing, and deleting it is fine', () async {
      final s = Secrets(MemoryBackend());
      expect(await s.read('account:https://jagnar.com'), isNull);
      await s.delete('account:https://jagnar.com');
    });

    test('keeps only names it knows, and never an empty secret', () async {
      final s = Secrets(MemoryBackend());
      for (final bad in ['', 'machine:', 'account:', 'token', 'Machine:m1']) {
        expect(() => s.write(bad, 'x'), throwsArgumentError, reason: bad);
        expect(() => s.read(bad), throwsArgumentError, reason: bad);
      }
      expect(() => s.write('machine:m1', ''), throwsArgumentError);
    });

    test('lists by kind, and applies the core\'s changes', () async {
      final s = Secrets(MemoryBackend());
      await s.write('machine:m1', 'a');
      await s.write('machine:m2', 'b');
      await s.apply('account:https://jagnar.com', '{"kind":"browser","refresh":"r1"}');
      expect((await s.withPrefix(machinePrefix)).keys, unorderedEquals(['machine:m1', 'machine:m2']));
      expect((await s.withPrefix(accountPrefix)).keys, ['account:https://jagnar.com']);
      await s.apply('account:https://jagnar.com', null);
      expect(await s.withPrefix(accountPrefix), isEmpty);
    });
  });

  group('kept machines', () {
    test('a pairing kept is there after a restart, and forgotten when asked', () async {
      final b = MemoryBackend();
      final first = Machines(Secrets(b), read: readFake);
      await first.keep(fakeMachine('m1', 'Office Mac'));
      expect(b.items.keys, ['machine:m1']);
      expect(b.items['machine:m1'], contains('a2V5'), reason: 'the whole pairing, key included, is in the store');

      // A restart: a new list over the same store.
      final again = Machines(Secrets(b), read: readFake);
      await again.load();
      expect(again.value.map((m) => m.name), ['Office Mac']);

      await again.forget(again.value.single);
      expect(again.value, isEmpty);
      expect(b.items, isEmpty);
    });

    test('a kept pairing that cannot be read is not shown, and not deleted', () async {
      final b = MemoryBackend()..items['machine:bad'] = jsonEncode({'master_id': 'bad', 'master_name': 'x', 'key': ''});
      final m = Machines(Secrets(b), read: readFake);
      await m.load();
      expect(m.value, isEmpty);
      expect(b.items.keys, ['machine:bad']);
    });
  });
}
