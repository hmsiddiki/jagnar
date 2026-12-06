// The paired machines this phone keeps: each pairing (key included) in the secret store under `machine:<id>`,
// read back through the core at start, so a pairing lasts across restarts and never sits in a plain file.

import 'package:material_ui/material_ui.dart';

import 'rust/api/machines.dart' as core;
import 'secrets.dart';

/// Reads a kept pairing (the core checks it is whole); tests hand in their own.
typedef ReadKept = core.PairedMachine Function(String kept);

core.PairedMachine readKept(String kept) => core.readKeptMachine(kept: kept);

class Machines extends ValueNotifier<List<core.PairedMachine>> {
  Machines(this._secrets, {ReadKept? read, List<core.PairedMachine> initial = const []})
    : _read = read ?? readKept,
      super(List.unmodifiable(initial));

  final Secrets _secrets;
  final ReadKept _read;

  /// The kept pairings, by name. One that cannot be read is left where it is (and not shown).
  Future<void> load() async {
    final kept = await _secrets.withPrefix(machinePrefix);
    final out = <core.PairedMachine>[];
    for (final text in kept.values) {
      try {
        out.add(_read(text));
      } catch (_) {}
    }
    out.sort((a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase()));
    value = List.unmodifiable(out);
  }

  /// Keeps a new pairing (a machine paired again replaces the one before).
  Future<void> keep(core.PairedMachine m) async {
    await _secrets.write(m.keptName, m.kept);
    await load();
  }

  /// Forgets a pairing on this phone.
  Future<void> forget(core.PairedMachine m) async {
    await _secrets.delete(m.keptName);
    await load();
  }
}
