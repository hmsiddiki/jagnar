// The links to the paired machines (PLAN-MOBILE step 6): one per machine, opened through the core with the kept
// pairing, straight over the home network when the machine offers it and through the relay elsewhere. A link that
// ends while the app is in front is tried again after a short wait; when the app comes back to the front (Android
// closes sockets in the background) every machine without a link is tried again at once.

import 'dart:async';
import 'dart:convert';

import 'package:flutter_rust_bridge/flutter_rust_bridge.dart' show AnyhowException;
import 'package:material_ui/material_ui.dart';

import 'rust/api/links.dart' as core;
import 'rust/api/machines.dart' show PairedMachine;

/// The start of a guarded machine's answer before the code (guard.rs NEEDED in the core).
const guardNeeded = 'guard: code needed';

/// The reason to show beside the code box, without the core's marker.
String guardWhy(String text) {
  final at = text.indexOf(guardNeeded);
  if (at < 0) return text;
  final rest = text.substring(at + guardNeeded.length).replaceFirst(RegExp(r'^[:\s]+'), '').trim();
  return rest.isEmpty ? 'This computer asks for the code from your authenticator app.' : rest;
}

/// How a machine is reached now.
enum Road { connecting, direct, relay, offline }

class LinkState {
  const LinkState(this.road, [this.why, this.reconnecting = false]);
  final Road road;

  /// Why it is offline (the core's words), if known.
  final String? why;

  /// PLAN-MULTI-RELAY 9: a link that was up is being tried again, for under a minute in front: the screens say
  /// "Reconnecting…" quietly instead of the red "not reachable".
  final bool reconnecting;

  bool get up => road == Road.direct || road == Road.relay;

  /// The computer removed this phone from its paired devices (a lost phone): it is never tried again, only a new
  /// pairing reaches it. The master's own words, which every Jagnar master sends for a pairing it does not know.
  bool get unpaired => road == Road.offline && (why?.contains('no longer paired') ?? false);
}

/// A project on a machine, as its master lists it.
class Project {
  const Project({required this.id, required this.name, required this.path, this.missing = false});
  final String id;
  final String name;
  final String path;

  /// Its folder is not there any more.
  final bool missing;

  static Project fromJson(Map<String, dynamic> j) => Project(
    id: j['id'] as String? ?? '',
    name: j['name'] as String? ?? '',
    path: j['path'] as String? ?? '',
    missing: j['missing'] == true,
  );
}

/// The machine and project picked on the phone (what Runs and Chat work on).
class Picked {
  const Picked(this.machine, this.project);
  final PairedMachine machine;
  final Project project;
}

/// One item of a watch: the command's answer (first) or one of its events.
class Watched {
  const Watched(this.isAnswer, this.value);
  final bool isAnswer;
  final Object? value;
}

/// Opens a link with a kept pairing: its roads ("direct", "relay", "closed") come on the stream, an error when it
/// cannot be opened. Tests hand in their own.
typedef OpenLink = Stream<String> Function(String kept);

/// Calls a command on a machine's link: arguments and answer as JSON text.
typedef CallLink = Future<String> Function(String id, String cmd, String args);

typedef CloseLink = void Function(String id);

/// Calls a streaming command on a machine's link: JSON text items, first `{"answer": …}`, then `{"event": …}` each.
typedef WatchLink = Stream<String> Function(String id, String cmd, String args);

/// Gives a machine this phone's push token (step 11).
typedef GiveToken = Future<void> Function(String id, String token);

/// PLAN-MULTI-RELAY 9: checks every open link now (the app came back to the front).
typedef CheckLinks = void Function();

/// The core's errors on a stream come wrapped (and may carry a backtrace); the app shows only their words.
final _plainErrors = StreamTransformer<String, String>.fromHandlers(
  handleError: (e, st, sink) =>
      sink.addError(e is AnyhowException ? e.message.split('\n\nStack backtrace').first.trim() : e, st),
);

Stream<String> openWithCore(String kept) => core.linkOpen(kept: kept).map((c) => c.road).transform(_plainErrors);

Future<String> callWithCore(String id, String cmd, String args) => core.linkCall(id: id, cmd: cmd, args: args);

void closeWithCore(String id) => core.linkClose(id: id);

void checkWithCore() => core.linkCheckAll();

Future<void> giveTokenWithCore(String id, String token) => core.linkPushToken(id: id, token: token);

Stream<String> watchWithCore(String id, String cmd, String args) =>
    core.linkWatch(id: id, cmd: cmd, args: args).transform(_plainErrors);

/// The waits before trying a lost machine again: 5 s, 15 s, 30 s, then every minute.
Duration retryWait(int tries) => Duration(seconds: const [5, 15, 30, 60][tries.clamp(0, 3)]);

class Links extends ChangeNotifier {
  Links({
    OpenLink? open,
    CallLink? call,
    CloseLink? close,
    WatchLink? watch,
    GiveToken? giveToken,
    CheckLinks? check,
    Duration Function(int tries)? wait,
    this.quietFor = const Duration(minutes: 1),
  }) : _open = open ?? openWithCore,
       _call = call ?? callWithCore,
       _watch = watch ?? watchWithCore,
       _close = close ?? closeWithCore,
       _giveToken = giveToken ?? giveTokenWithCore,
       _check = check ?? checkWithCore,
       _wait = wait ?? retryWait;

  final OpenLink _open;
  final CallLink _call;
  final WatchLink _watch;
  final CloseLink _close;
  final GiveToken _giveToken;
  final CheckLinks _check;
  final Duration Function(int tries) _wait;

  /// How long a link that was up is tried again quietly in front before it shows as not reachable.
  final Duration quietFor;

  /// The machines whose link was up and is being tried again quietly, with the timer that ends the quiet time.
  final _quiet = <String, Timer>{};

  /// This phone's push token (step 11): given to each machine when its link comes up, and to all when it changes.
  String _pushToken = '';

  final _states = <String, LinkState>{};
  final _subs = <String, StreamSubscription<String>>{};
  final _retries = <String, Timer>{};
  final _tries = <String, int>{};
  final _kept = <String, PairedMachine>{};

  /// The machines whose link has been up since the app started.
  final _everUp = <String>{};
  bool _front = true;
  bool _gone = false;

  LinkState stateOf(String id) => _states[id] ?? const LinkState(Road.offline);

  void _set(String id, LinkState s) {
    if (_gone) return;
    _states[id] = s;
    notifyListeners();
  }

  /// Opens (again) the link to a machine.
  void connect(PairedMachine m) {
    if (_gone) return;
    final id = m.id;
    _kept[id] = m;
    _retries.remove(id)?.cancel();
    _subs.remove(id)?.cancel();
    _set(id, LinkState(Road.connecting, null, _quiet.containsKey(id)));
    Stream<String> roads;
    try {
      roads = _open(m.kept);
    } catch (e) {
      _lost(id, '$e');
      return;
    }
    _subs[id] = roads.listen(
      (road) {
        final wasUp = stateOf(id).up;
        if (road != 'direct' && road != 'relay' && wasUp) _quietly(id);
        switch (road) {
          case 'direct':
            _tries[id] = 0;
            _quiet.remove(id)?.cancel();
            _set(id, const LinkState(Road.direct));
            if (!wasUp) _came(id);
          case 'relay':
            _tries[id] = 0;
            _quiet.remove(id)?.cancel();
            _set(id, const LinkState(Road.relay));
            if (!wasUp) _came(id);
          default:
            _subs.remove(id)?.cancel();
            _lost(id, 'The connection ended.');
        }
      },
      onError: (Object e) {
        if (stateOf(id).up) _quietly(id);
        _subs.remove(id)?.cancel();
        _lost(id, '$e');
      },
    );
  }

  /// A link that was up went down in front: it is tried again quietly for [quietFor] (from the first loss; losses
  /// again within it do not lengthen it).
  void _quietly(String id) {
    if (!_front || _gone || _quiet.containsKey(id)) return;
    _quiet[id] = Timer(quietFor, () {
      _quiet.remove(id);
      final s = stateOf(id);
      if (!s.up) _set(id, LinkState(s.road, s.why));
    });
  }

  /// A machine paired without a name (its remote access had none) is told by its own name; the app keeps it.
  void Function(String id, String host)? onHost;

  /// A paired machine told its lasting machine id (its `hello`): how the app knows a pairing is one of the account's
  /// own computers (PLAN-ACCOUNT-DEVICES 8, matched by machine id only, as the computers do).
  void Function(String id, String machineId)? onMachineId;

  /// The link to `id` just came up: it gets the push token, and a machine without a name is asked for its own (a
  /// paired one for its machine id too, when the app listens for it).
  void _came(String id) {
    _everUp.add(id);
    _give(id);
    final m = _kept[id];
    final keep = onHost;
    final wantHost = m != null && m.name.isEmpty && keep != null;
    final machineId = onMachineId;
    final wantMachine = machineId != null && m != null && m.keptName.isNotEmpty;
    if (!wantHost && !wantMachine) return;
    call(id, 'hello')
        .then((hello) {
          if (hello is! Map) return;
          final host = '${hello['host'] ?? ''}'.trim();
          if (wantHost && host.isNotEmpty) keep(id, host);
          final machine = '${hello['machineId'] ?? ''}'.trim();
          if (wantMachine && machine.isNotEmpty) machineId(id, machine);
        })
        .catchError((Object _) {});
  }

  /// Hands the push token to the machine `id` (nothing while there is none; a failure waits for the next link).
  void _give(String id) {
    final t = _pushToken;
    if (t.isEmpty) return;
    _giveToken(id, t).catchError((Object _) {});
  }

  /// The phone's push token is new: every linked machine gets it now, the others when they link.
  void setPushToken(String token) {
    if (token == _pushToken) return;
    _pushToken = token;
    for (final id in _states.keys.toList()) {
      if (stateOf(id).up) _give(id);
    }
  }

  /// Offline, and tried again later while the app is in front.
  void _lost(String id, String why) {
    final quiet = _quiet.containsKey(id) && !why.contains('no longer paired');
    if (!quiet) _quiet.remove(id)?.cancel();
    _set(id, LinkState(Road.offline, why, quiet));
    if (!_front || _gone || stateOf(id).unpaired) return;
    final tries = _tries[id] ?? 0;
    _tries[id] = tries + 1;
    _retries.remove(id)?.cancel();
    _retries[id] = Timer(_wait(tries), () {
      _retries.remove(id);
      final m = _kept[id];
      if (m != null && _front && !(stateOf(id).up || stateOf(id).road == Road.connecting)) connect(m);
    });
  }

  /// Links the machines kept now: opens those without one, closes those no longer kept.
  void keepUp(List<PairedMachine> machines) {
    if (_gone) return;
    final ids = {for (final m in machines) m.id};
    for (final id in _kept.keys.toList()) {
      if (!ids.contains(id)) forget(id);
    }
    for (final m in machines) {
      final s = stateOf(m.id);
      // A removed phone paired anew with the same computer has a new pairing: that one is tried.
      final repaired = s.unpaired && _kept[m.id]?.kept != m.kept;
      if (!s.up && s.road != Road.connecting && (!s.unpaired || repaired)) connect(m);
      _kept[m.id] = m;
    }
  }

  /// The app went to the background: no tries until it comes back.
  void toBackground() {
    _front = false;
    for (final t in [..._retries.values, ..._quiet.values]) {
      t.cancel();
    }
    _retries.clear();
    _quiet.clear();
  }

  /// The app is in front again: every machine without a link is tried at once, quietly for a minute when it had
  /// been reached before (Android closes links in the background; that is no failure to show in red). The links
  /// still shown as up are checked at once (PLAN-MULTI-RELAY 9): one Android let die in the background is found in a
  /// few seconds and tried again, instead of at its next ping.
  void toFront(List<PairedMachine> machines) {
    _front = true;
    _tries.clear();
    if (machines.any((m) => stateOf(m.id).up)) {
      try {
        _check();
      } catch (_) {}
    }
    for (final m in machines) {
      final s = _states[m.id];
      if (s != null && !s.up && !s.unpaired && s.why != null && _everUp.contains(m.id)) {
        _quietly(m.id);
        _set(m.id, LinkState(s.road, s.why, true));
      }
    }
    keepUp(machines);
  }

  /// Closes and forgets a machine's link.
  void forget(String id) {
    _retries.remove(id)?.cancel();
    _quiet.remove(id)?.cancel();
    _subs.remove(id)?.cancel();
    _kept.remove(id);
    _tries.remove(id);
    _codeNeeded.remove(id);
    if (_states.remove(id) != null) notifyListeners();
    try {
      _close(id);
    } catch (_) {}
  }

  /// PLAN-ACCOUNT-DEVICES 18: the machines that ask for the authenticator code, and why (the machine's words).
  final _codeNeeded = <String, String>{};

  /// Why the machine `id` asks for the code from the authenticator app; null when it does not (or got it).
  String? codeNeeded(String id) => _codeNeeded[id];

  /// Calls a command on a machine; gives its JSON answer decoded. A guarded machine's "code needed" answer is noted,
  /// so its screen shows the code box.
  Future<Object?> call(String id, String cmd, [Map<String, Object?> args = const {}]) async {
    try {
      return jsonDecode(await _call(id, cmd, jsonEncode(args)));
    } catch (e) {
      final text = '$e';
      if (text.contains(guardNeeded) && _codeNeeded[id] != text) {
        _codeNeeded[id] = text;
        notifyListeners();
      }
      rethrow;
    }
  }

  /// Sends the code from the authenticator app to the guarded machine `id` over its sealed link; the machine checks
  /// it with jagnar.com. A wrong or used code throws the machine's words and the box stays.
  Future<void> sendCode(String id, String code) async {
    await call(id, 'guard_code', {'code': code.replaceAll(RegExp(r'\s'), '')});
    if (_codeNeeded.remove(id) != null) notifyListeners();
  }

  /// Calls a streaming command (`plan_run_watch`, …): its answer, then each event, decoded. A watch item is a
  /// [Watched]; the stream ends with the link.
  Stream<Watched> watch(String id, String cmd, [Map<String, Object?> args = const {}]) =>
      _watch(id, cmd, jsonEncode(args)).map((line) {
        final j = jsonDecode(line) as Map<String, dynamic>;
        return j.containsKey('answer') ? Watched(true, j['answer']) : Watched(false, j['event']);
      });

  /// The machine's projects, by name (the master's list).
  Future<List<Project>> projects(String id) async {
    final list = await call(id, 'projects_list');
    final out = [
      for (final p in (list as List? ?? const []))
        if (p is Map<String, dynamic>) Project.fromJson(p),
    ];
    out.sort((a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase()));
    return out;
  }

  @override
  void dispose() {
    for (final id in _kept.keys.toList()) {
      forget(id);
    }
    _gone = true;
    super.dispose();
  }
}
