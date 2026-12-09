// The paired machines this phone keeps: each pairing (key included) in the secret store under `machine:<id>`,
// read back through the core at start, so a pairing lasts across restarts and never sits in a plain file.

import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import 'rust/api/machines.dart' as core;
import 'secrets.dart';

/// Reads a kept pairing (the core checks it is whole); tests hand in their own.
typedef ReadKept = core.PairedMachine Function(String kept);

core.PairedMachine readKept(String kept) => core.readKeptMachine(kept: kept);

/// Pairs with a master through a relay by the code it shows, telling it this phone's account id; tests hand in their
/// own.
typedef PairWith =
    Future<core.PairedMachine> Function(String relay, String code, String phoneName, String phoneId);

Future<core.PairedMachine> pairWithCore(String relay, String code, String phoneName, String phoneId) =>
    core.pairMachine(relay: relay, code: code, phoneName: phoneName, phoneId: phoneId);

/// Reads a scanned QR code or a typed code as the relay and the code (an error says why it is not one).
typedef ReadLink = core.PairLink Function(String text);

core.PairLink readLinkWithCore(String text) => core.readPairLink(text: text);

class Machines extends ValueNotifier<List<core.PairedMachine>> {
  Machines(
    this._secrets, {
    ReadKept? read,
    PairWith? pair,
    ReadLink? readLink,
    List<core.PairedMachine> initial = const [],
  }) : _read = read ?? readKept,
       _pair = pair ?? pairWithCore,
       readLink = readLink ?? readLinkWithCore,
       super(List.unmodifiable(initial));

  final Secrets _secrets;
  final ReadKept _read;
  final PairWith _pair;
  final ReadLink readLink;

  /// Pairs this phone with a computer and keeps the pairing; gives the machine paired with. The computer is told this
  /// phone's account id, so removing the phone on jagnar.com removes it there too.
  Future<core.PairedMachine> pair(core.PairLink link, String phoneName) async {
    final m = await _pair(link.relay, link.code, phoneName.trim(), await _secrets.phoneId());
    await keep(m);
    await _secrets.keepPhoneName(phoneName);
    return m;
  }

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

  /// A pairing kept without a name gets the computer's own name (its `hello` host), so every screen shows it.
  Future<void> nameFromHost(String id, String host) async {
    final m = value.where((m) => m.id == id).firstOrNull;
    if (m == null || m.name.isNotEmpty || host.trim().isEmpty) return;
    final kept = jsonDecode(m.kept) as Map<String, dynamic>;
    kept['master_name'] = host.trim();
    final named = _read(jsonEncode(kept));
    await _secrets.write(m.keptName, named.kept);
    await load();
  }

  /// Forgets a pairing on this phone.
  Future<void> forget(core.PairedMachine m) async {
    await _secrets.delete(m.keptName);
    await load();
  }
}
