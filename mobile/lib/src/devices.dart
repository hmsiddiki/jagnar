// The account's devices on the phone (PLAN-ACCOUNT-DEVICES 8): your computers in one list with no pairing, this
// phone's own code until one of them approves it, and the new devices waiting for a Yes from this phone. The core does
// the work (keys, approvals, the sealed links); this side asks it after a sign-in, when the app comes to the front and
// every few minutes while it is there, and shows what it says.

import 'dart:async';
import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import 'rust/api/devices.dart' as core;
import 'rust/api/machines.dart' show PairedMachine;
import 'secrets.dart';

/// One look at the account's devices (tests hand in their own).
typedef LookDevices = Future<core.AccountDevices> Function();

/// The owner's answer on a new device's card (tests hand in their own).
typedef AnswerDevice = Future<core.AccountDevices> Function(String signKey, String sealKey, bool yes);

Future<core.AccountDevices> lookWithCore() => core.accountDevices();

Future<core.AccountDevices> answerWithCore(String signKey, String sealKey, bool yes) =>
    core.accountDeviceAnswer(signKey: signKey, sealKey: sealKey, yes: yes);

/// How often the list is looked at again while the app is in front (the computers look every five minutes too).
const lookEvery = Duration(minutes: 5);

/// How soon a look that failed (poor internet) is made again while the app is in front; also how often a signed-in
/// phone that waits for its approval looks (a two-step sign-in is let in by a computer within seconds, with no card).
const lookAgain = Duration(seconds: 20);

/// The computers of the last look, kept so the next start shows them before jagnar.com answers. Only what the list
/// shows: opening one still needs the core's own trust, which names the keys.
const _keptList = '${prefPrefix}devices';

class YourDevices extends ChangeNotifier {
  YourDevices({LookDevices? look, AnswerDevice? answer, Secrets? secrets})
    : _look = look ?? lookWithCore,
      _secrets = secrets,
      _answer = answer ?? answerWithCore;

  final LookDevices _look;
  final AnswerDevice _answer;
  final Secrets? _secrets;

  /// The last answer (null: not signed in, or not looked at yet).
  core.AccountDevices? _seen;
  core.AccountDevices? get seen => _seen;

  /// Why the last look failed (offline, signed out), if it did; the last list stays shown meanwhile.
  String? why;

  Timer? _timer;
  Timer? _again;
  bool _gone = false;
  bool _looking = false;

  /// This phone is signed in and approved: it reaches the account's computers.
  bool get approved => _seen?.approved ?? false;

  /// This phone's code while it waits for a computer's Yes (empty once approved).
  String get waitingCode => _seen == null || approved ? '' : _seen!.code;

  /// New devices waiting for a Yes here.
  List<core.DeviceAsk> get asks => approved ? _seen!.ask : const [];

  /// Their lasting machine ids, by link id (to know a pairing with the same computer).
  Map<String, String> get machineIds => {
    if (approved)
      for (final d in _seen!.devices)
        if (d.kept.isNotEmpty && d.machine.isNotEmpty) d.linkId: d.machine,
  };

  /// Your other computers that open over an account link, as machines the links and screens know.
  List<PairedMachine> get machines => [
    if (approved)
      for (final d in _seen!.devices)
        if (d.kept.isNotEmpty) PairedMachine(id: d.linkId, name: d.name, relay: '', keptName: '', kept: d.kept),
  ];

  /// At start, signed in: the computers of the last look, until this start's first look is done.
  Future<void> showKept() async {
    try {
      final text = await _secrets?.read(_keptList);
      if (text == null || _seen != null || _gone) return;
      final list = [
        for (final d in jsonDecode(text) as List)
          core.AccountDevice(
            id: d['id'] as String,
            name: d['name'] as String,
            system: d['system'] as String,
            kind: d['kind'] as String,
            online: false,
            seen: 0,
            isThis: false,
            machine: d['machine'] as String,
            linkId: d['linkId'] as String,
            kept: d['kept'] as String,
          ),
      ];
      if (list.isEmpty || _seen != null || _gone) return;
      _seen = core.AccountDevices(devices: list, approved: true, code: '', ask: const []);
      notifyListeners();
    } catch (_) {
      // Not readable: the look brings the list.
    }
  }

  String? _written;
  Future<void> _writing = Future.value();

  void _keepList() {
    final secrets = _secrets;
    if (secrets == null) return;
    final text = approved
        ? jsonEncode([
            for (final d in _seen!.devices)
              if (d.kept.isNotEmpty)
                {
                  'id': d.id,
                  'name': d.name,
                  'system': d.system,
                  'kind': d.kind,
                  'machine': d.machine,
                  'linkId': d.linkId,
                  'kept': d.kept,
                },
          ])
        : '';
    if (text == _written) return;
    _written = text;
    _writing = _writing
        .then((_) => text.isEmpty ? secrets.delete(_keptList) : secrets.write(_keptList, text))
        .catchError((_) {});
  }

  /// One look now (a look already going is not started twice).
  Future<void> refresh() async {
    if (_looking || _gone) return;
    _looking = true;
    try {
      _set(await _look(), null);
      // Signed in and not approved yet: looked at again soon, not in five minutes.
      if (!approved && _seen != null) {
        _again?.cancel();
        if (_timer != null) _again = Timer(lookAgain, refresh);
      }
    } catch (e) {
      final text = _text(e);
      // Signed out: nothing of the account is shown any more.
      if (text.startsWith('Not signed in') || text.startsWith('Signed out by the site')) {
        _set(null, null);
      } else {
        why = text;
        _again?.cancel();
        if (_timer != null) _again = Timer(lookAgain, refresh);
        if (!_gone) notifyListeners();
      }
    } finally {
      _looking = false;
    }
  }

  /// The owner said Yes or No on a new device's card; an error comes back to show.
  Future<String?> answer(core.DeviceAsk ask, bool yes) async {
    try {
      _set(await _answer(ask.signKey, ask.sealKey, yes), null);
      return null;
    } catch (e) {
      return _text(e);
    }
  }

  /// Signed out: the list is emptied.
  void clear() => _set(null, null);

  /// Looks every few minutes from now on (the first look comes after the sign-in's report).
  void keepLooking() {
    _timer?.cancel();
    _timer = Timer.periodic(lookEvery, (_) {
      // Only once a look was made (signed in): a failed one (offline) is tried again too.
      if (_seen != null || why != null) refresh();
    });
  }

  /// Back in front: one look now, then every few minutes.
  void toFront() {
    keepLooking();
    refresh();
  }

  void toBackground() {
    _again?.cancel();
    _timer?.cancel();
    _timer = null;
  }

  void _set(core.AccountDevices? seen, String? why) {
    if (_gone) return;
    _seen = seen;
    this.why = why;
    _keepList();
    notifyListeners();
  }

  @override
  void dispose() {
    _gone = true;
    _again?.cancel();
    _timer?.cancel();
    super.dispose();
  }

  static String _text(Object e) => e is String ? e : e.toString();
}
