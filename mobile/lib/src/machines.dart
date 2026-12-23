// The paired machines this phone keeps: each pairing (key included) in the secret store under `machine:<id>`,
// read back through the core at start, so a pairing lasts across restarts and never sits in a plain file.
//
// PLAN-ACCOUNT-DEVICES 8: the account's own computers join the list with no pairing (devices.dart hands them in). They
// come first ("Your devices"); a computer of the account that this phone also paired with keeps using its pairing
// (matched by its machine id, which the pairing's `hello` tells; never by name) until pairings move over; the other
// pairings are "Other people's machines".

import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import 'rust/api/machines.dart' as core;
import 'secrets.dart';

/// Reads a kept pairing (the core checks it is whole); tests hand in their own.
typedef ReadKept = core.PairedMachine Function(String kept);

core.PairedMachine readKept(String kept) => core.readKeptMachine(kept: kept);

/// Pairs with a master through a relay by the code it shows, telling it this phone's account id; tests hand in their
/// own.
typedef PairWith = Future<core.PairedMachine> Function(String relay, String code, String phoneName, String phoneId);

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
       _paired = List.unmodifiable(initial),
       super(List.unmodifiable(initial));

  final Secrets _secrets;
  final ReadKept _read;
  final PairWith _pair;
  final ReadLink readLink;

  /// The kept pairings, by name.
  List<core.PairedMachine> _paired;

  /// The account's computers that open with no pairing (devices.dart).
  List<core.PairedMachine> _yours = const [];

  /// The account's computers' machine ids, by their link id.
  Map<String, String> _yourMachineIds = const {};

  /// The paired machines' machine ids as their `hello` told them, by pairing id.
  final _pairedMachineIds = <String, String>{};

  /// A paired machine told its machine id (links.dart `onMachineId`).
  void noteMachineId(String id, String machineId) {
    if (_pairedMachineIds[id] == machineId) return;
    _pairedMachineIds[id] = machineId;
    _compose();
  }

  /// The ids in [value] that are your own devices (the rest are other people's machines).
  Set<String> _mine = const {};

  /// Whether the machine `id` is one of your own devices (on the account), not only paired.
  bool isYours(String id) => _mine.contains(id);

  /// The account's computers as devices.dart sees them now (empty: signed out or not approved), with their machine
  /// ids by link id.
  void setYours(List<core.PairedMachine> devices, [Map<String, String> machineIds = const {}]) {
    _yours = List.unmodifiable(devices);
    _yourMachineIds = Map.unmodifiable(machineIds);
    _compose();
  }

  /// Your devices first (a paired one by its pairing), then the other pairings; each group by name.
  void _compose() {
    final used = <String>{};
    final mine = <core.PairedMachine>[];
    for (final d in _yours) {
      final machine = _yourMachineIds[d.id] ?? '';
      final p = machine.isEmpty
          ? null
          : _paired.where((p) => _pairedMachineIds[p.id] == machine && !used.contains(p.id)).firstOrNull;
      if (p != null) used.add(p.id);
      mine.add(p ?? d);
    }
    int byName(core.PairedMachine a, core.PairedMachine b) => a.name.toLowerCase().compareTo(b.name.toLowerCase());
    mine.sort(byName);
    final others = [
      for (final p in _paired)
        if (!used.contains(p.id)) p,
    ];
    _mine = {for (final m in mine) m.id};
    value = List.unmodifiable([...mine, ...others]);
  }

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
    _paired = List.unmodifiable(out);
    _compose();
  }

  /// Keeps a new pairing (a machine paired again replaces the one before).
  Future<void> keep(core.PairedMachine m) async {
    await _secrets.write(m.keptName, m.kept);
    await load();
  }

  /// A pairing kept without a name gets the computer's own name (its `hello` host), so every screen shows it.
  Future<void> nameFromHost(String id, String host) async {
    final m = _paired.where((m) => m.id == id).firstOrNull;
    if (m == null || m.name.isNotEmpty || host.trim().isEmpty) return;
    final kept = jsonDecode(m.kept) as Map<String, dynamic>;
    kept['master_name'] = host.trim();
    final named = _read(jsonEncode(kept));
    await _secrets.write(m.keptName, named.kept);
    await load();
  }

  /// Forgets a pairing on this phone (an account device has none to forget).
  Future<void> forget(core.PairedMachine m) async {
    if (m.keptName.isEmpty) return;
    await _secrets.delete(m.keptName);
    await load();
  }
}
