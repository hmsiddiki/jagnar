// The app lock (PLAN-MOBILE step 8, Settings, off by default): the phone's fingerprint or its PIN when the app opens
// (and when it comes back after a minute or more away), and, set apart, before risky actions (a git push, deleting
// files, a release). Its settings live in the Keystore beside the pairings, so they cannot be turned off by changing
// the app's files. Turning either on or off asks for the fingerprint or PIN first: whoever holds an unlocked phone
// cannot quietly switch it off.

import 'package:local_auth/local_auth.dart';
import 'package:material_ui/material_ui.dart';

import '../theme.dart';
import 'secrets.dart';

const _onOpenName = '${lockPrefix}open';
const _riskyName = '${lockPrefix}risky';

/// The phone's own check: fingerprint, face or its PIN, pattern or password.
abstract class DeviceCheck {
  /// The phone has a screen lock set up to check with.
  Future<bool> available();

  /// Asks for it; false when it was not given (cancelled, failed, or the phone cannot ask now).
  Future<bool> check(String reason);
}

class LocalAuthCheck implements DeviceCheck {
  final _auth = LocalAuthentication();

  @override
  Future<bool> available() async {
    try {
      return await _auth.isDeviceSupported();
    } catch (_) {
      return false;
    }
  }

  @override
  Future<bool> check(String reason) async {
    try {
      return await _auth.authenticate(localizedReason: reason, persistAcrossBackgrounding: true);
    } on LocalAuthException {
      return false;
    }
  }
}

class AppLock extends ChangeNotifier {
  AppLock(this._secrets, {DeviceCheck? check, DateTime Function()? now})
    : _device = check ?? LocalAuthCheck(),
      _now = now ?? DateTime.now;

  final Secrets _secrets;
  final DeviceCheck _device;
  final DateTime Function() _now;

  /// Back in front after this long away, a locked-on-open app asks again.
  static const relockAfter = Duration(minutes: 1);

  bool _loaded = false;
  bool _onOpen = false;
  bool _risky = false;
  bool _locked = false;
  bool _checking = false;
  DateTime? _away;

  /// The settings are read (until then nothing is shown, so nothing shows before a lock).
  bool get loaded => _loaded;

  /// Ask when the app opens.
  bool get onOpen => _onOpen;

  /// Ask before risky actions.
  bool get beforeRisky => _risky;

  /// The app is locked now: its screens are hidden until the owner unlocks it.
  bool get locked => _locked;

  /// The phone's check is up on screen now.
  bool get checking => _checking;

  Future<void> load() async {
    try {
      _onOpen = await _secrets.read(_onOpenName) == 'on';
      _risky = await _secrets.read(_riskyName) == 'on';
    } catch (_) {
      // An unreadable Keystore keeps the lock off: the pairings it holds cannot be read either.
    }
    _locked = _onOpen;
    _loaded = true;
    notifyListeners();
  }

  Future<bool> _ask(String reason) async {
    if (_checking) return false;
    _checking = true;
    notifyListeners();
    try {
      return await _device.check(reason);
    } finally {
      _checking = false;
      notifyListeners();
    }
  }

  /// Asks for the fingerprint or PIN; unlocks when given.
  Future<bool> unlock() async {
    if (!_locked) return true;
    final ok = await _ask('Unlock Jagnar');
    if (ok) {
      _locked = false;
      notifyListeners();
    }
    return ok;
  }

  /// Turns a setting on or off after the phone's check: null when done, else why not.
  Future<String?> _set(String name, bool on, String reason) async {
    if (!await _device.available()) {
      return 'Set up a fingerprint or a screen lock (PIN, pattern or password) on this phone first.';
    }
    if (!await _ask(reason)) return 'Not changed: the fingerprint or PIN was not given.';
    if (on) {
      await _secrets.write(name, 'on');
    } else {
      await _secrets.delete(name);
    }
    return null;
  }

  Future<String?> setOnOpen(bool on) async {
    if (on == _onOpen) return null;
    final why = await _set(_onOpenName, on, on ? 'Lock Jagnar when it opens' : 'Stop locking Jagnar');
    if (why == null) {
      _onOpen = on;
      notifyListeners();
    }
    return why;
  }

  Future<String?> setBeforeRisky(bool on) async {
    if (on == _risky) return null;
    final why = await _set(_riskyName, on, on ? 'Ask before risky actions' : 'Stop asking before risky actions');
    if (why == null) {
      _risky = on;
      notifyListeners();
    }
    return why;
  }

  /// The check before a risky action ([what], e.g. "Push to GitHub"): true to go ahead.
  Future<bool> confirmRisky(String what) async {
    if (!_risky) return true;
    return _ask(what);
  }

  /// The app went to the background (the phone's own check on screen does not count).
  void toBackground() {
    if (_checking) return;
    _away ??= _now();
  }

  /// Back in front: locked again when it was away long enough.
  void toFront() {
    final away = _away;
    _away = null;
    if (away == null || !_onOpen || _locked) return;
    if (_now().difference(away) >= relockAfter) {
      _locked = true;
      notifyListeners();
    }
  }
}

/// Gives the screens below the lock (for [confirmRisky]).
class LockScope extends InheritedNotifier<AppLock> {
  const LockScope({super.key, required AppLock lock, required super.child}) : super(notifier: lock);

  static AppLock? of(BuildContext context) => context.dependOnInheritedWidgetOfExactType<LockScope>()?.notifier;
}

/// Before a risky action: the fingerprint or PIN when the owner asked for it in Settings. True to go ahead; a screen
/// without the lock above it goes ahead.
Future<bool> confirmRisky(BuildContext context, String what) =>
    LockScope.of(context)?.confirmRisky(what) ?? Future.value(true);

/// Hides the app (every screen, pushed ones too) while it is locked, and follows the app to and from the background.
class LockGate extends StatefulWidget {
  const LockGate({super.key, required this.lock, required this.child});
  final AppLock lock;
  final Widget child;

  @override
  State<LockGate> createState() => _LockGateState();
}

class _LockGateState extends State<LockGate> with WidgetsBindingObserver {
  bool _asked = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    widget.lock.addListener(_changed);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    widget.lock.removeListener(_changed);
    super.dispose();
  }

  /// Newly locked: the phone's check comes up by itself once; after that it is the Unlock button.
  void _changed() {
    final l = widget.lock;
    if (!l.locked) {
      _asked = false;
    } else if (l.loaded && !_asked && WidgetsBinding.instance.lifecycleState != AppLifecycleState.paused) {
      _asked = true;
      WidgetsBinding.instance.addPostFrameCallback((_) => l.unlock());
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    switch (state) {
      case AppLifecycleState.resumed:
        widget.lock.toFront();
      case AppLifecycleState.paused || AppLifecycleState.hidden:
        widget.lock.toBackground();
      default:
    }
  }

  @override
  Widget build(BuildContext context) {
    return LockScope(
      lock: widget.lock,
      child: ListenableBuilder(
        listenable: widget.lock,
        builder: (context, child) {
          final l = widget.lock;
          final hidden = !l.loaded || l.locked;
          return Stack(
            children: [
              Offstage(
                offstage: hidden,
                child: TickerMode(enabled: !hidden, child: child!),
              ),
              if (hidden) _LockScreen(lock: l),
            ],
          );
        },
        child: widget.child,
      ),
    );
  }
}

class _LockScreen extends StatelessWidget {
  const _LockScreen({required this.lock});
  final AppLock lock;

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    return Material(
      key: const Key('lock-screen'),
      color: Theme.of(context).colorScheme.surface,
      child: !lock.loaded
          ? const SizedBox.expand()
          : SafeArea(
              child: Center(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Image.asset('assets/logo.png', width: 72, height: 72),
                    const SizedBox(height: Space.s4),
                    Text('Jagnar is locked', style: t.titleMedium),
                    const SizedBox(height: Space.s6),
                    FilledButton.icon(
                      key: const Key('unlock'),
                      onPressed: lock.checking ? null : lock.unlock,
                      icon: const Icon(Icons.fingerprint),
                      label: const Text('Unlock'),
                    ),
                  ],
                ),
              ),
            ),
    );
  }
}

/// The Settings sheet: the app lock.
Future<void> showSettings(BuildContext context, AppLock lock) {
  return showModalBottomSheet<void>(
    context: context,
    showDragHandle: true,
    builder: (context) => _SettingsSheet(lock: lock),
  );
}

class _SettingsSheet extends StatefulWidget {
  const _SettingsSheet({required this.lock});
  final AppLock lock;

  @override
  State<_SettingsSheet> createState() => _SettingsSheetState();
}

class _SettingsSheetState extends State<_SettingsSheet> {
  String? _why;

  Future<void> _change(Future<String?> Function() set) async {
    final why = await set();
    if (mounted) setState(() => _why = why);
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    final l = widget.lock;
    return SafeArea(
      child: ListenableBuilder(
        listenable: l,
        builder: (context, _) => Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(Space.s6, 0, Space.s6, Space.s2),
              child: Text('Settings', style: t.titleLarge),
            ),
            SwitchListTile(
              key: const Key('lock-on-open'),
              title: const Text('Lock when Jagnar opens'),
              subtitle: const Text('Fingerprint or the phone\'s PIN, also after a minute or more away.'),
              value: l.onOpen,
              onChanged: l.checking ? null : (on) => _change(() => l.setOnOpen(on)),
            ),
            SwitchListTile(
              key: const Key('lock-before-risky'),
              title: const Text('Ask before risky actions'),
              subtitle: const Text('A git push, deleting files or a release asks for the fingerprint or PIN first.'),
              value: l.beforeRisky,
              onChanged: l.checking ? null : (on) => _change(() => l.setBeforeRisky(on)),
            ),
            if (_why != null)
              Padding(
                padding: const EdgeInsets.fromLTRB(Space.s6, Space.s2, Space.s6, 0),
                child: Text(_why!, key: const Key('lock-why'), style: t.bodySmall),
              ),
            const SizedBox(height: Space.s6),
          ],
        ),
      ),
    );
  }
}
