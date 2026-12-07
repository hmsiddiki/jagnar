// Push notifications (PLAN-MOBILE step 11). The phone gets a Firebase token and gives it to every paired computer
// over the sealed link; a new Inbox item there makes Jagnar's relay send a push that says nothing of it ("Something
// needs you.", with only the computer's id and the item's id). A tap opens the app at that item, fetched over the
// sealed link like any other.
//
// The Firebase settings of the Android app come in at build time (--dart-define, from the publisher folder's
// firebase-google-services.json; none of them is a secret). A build without them has no pushes and works as before.

import 'dart:async';

import 'package:firebase_core/firebase_core.dart';
import 'package:firebase_messaging/firebase_messaging.dart';

/// A tapped push: which computer, and the Inbox item (empty: the Inbox itself).
class PushTap {
  const PushTap(this.machine, this.item);
  final String machine;
  final String item;

  /// The tap's data as the relay sends it; null when it is not Jagnar's.
  static PushTap? fromData(Map<String, dynamic> data) {
    final m = data['master'];
    if (m is! String || m.isEmpty) return null;
    final i = data['item'];
    return PushTap(m, i is String ? i : '');
  }
}

/// Where tokens and taps come from: Firebase on the phone, a fake in the tests.
abstract class PushBackend {
  /// Starts and asks the owner once for notifications; the token, or null (no pushes: refused, or no Firebase).
  Future<String?> start();
  Stream<String> get tokenChanges;
  Stream<PushTap> get taps;

  /// The tap that opened the app from closed, once.
  Future<PushTap?> openedWith();
}

/// The Firebase settings given at build time; null when the build has none.
FirebaseOptions? buildOptions() {
  const apiKey = String.fromEnvironment('FCM_API_KEY');
  const appId = String.fromEnvironment('FCM_APP_ID');
  const sender = String.fromEnvironment('FCM_SENDER_ID');
  const project = String.fromEnvironment('FCM_PROJECT_ID');
  if (apiKey.isEmpty || appId.isEmpty || sender.isEmpty || project.isEmpty) return null;
  return const FirebaseOptions(apiKey: apiKey, appId: appId, messagingSenderId: sender, projectId: project);
}

class FirebasePush implements PushBackend {
  FirebasePush(this.options);
  final FirebaseOptions? options;
  bool _on = false;

  @override
  Future<String?> start() async {
    final o = options;
    if (o == null) return null;
    try {
      await Firebase.initializeApp(options: o);
      final m = FirebaseMessaging.instance;
      final s = await m.requestPermission();
      if (s.authorizationStatus == AuthorizationStatus.denied) return null;
      _on = true;
      // The registration token, which the relay's FCM v1 send takes as message.token. Its successor (register() and
      // onRegistered) gives an installation id for a newer send that the relay does not use.
      // ignore: deprecated_member_use
      return await m.getToken();
    } catch (_) {
      // No Google Play services, no network at the first start: no pushes this time.
      return null;
    }
  }

  @override
  Stream<String> get tokenChanges =>
      // ignore: deprecated_member_use
      _on ? FirebaseMessaging.instance.onTokenRefresh : const Stream.empty();

  @override
  Stream<PushTap> get taps => _on
      ? FirebaseMessaging.onMessageOpenedApp.map((m) => PushTap.fromData(m.data)).where((t) => t != null).cast()
      : const Stream.empty();

  @override
  Future<PushTap?> openedWith() async {
    if (!_on) return null;
    final m = await FirebaseMessaging.instance.getInitialMessage();
    return m == null ? null : PushTap.fromData(m.data);
  }
}

/// The phone's push state: the token the links hand to each computer, and the taps the app opens.
class Push {
  Push(this.backend);
  final PushBackend backend;

  /// Empty until Firebase gave one (or when pushes are off).
  String token = '';
  final _tokens = StreamController<String>.broadcast();
  final _taps = StreamController<PushTap>.broadcast();
  final _subs = <StreamSubscription<Object?>>[];

  /// The token whenever it changes.
  Stream<String> get tokens => _tokens.stream;
  Stream<PushTap> get taps => _taps.stream;

  Future<void> start() async {
    final t = await backend.start();
    if (t != null && t.isNotEmpty) _setToken(t);
    _subs.add(backend.tokenChanges.listen(_setToken));
    _subs.add(backend.taps.listen(_taps.add));
    final first = await backend.openedWith();
    if (first != null) _taps.add(first);
  }

  void _setToken(String t) {
    if (t == token) return;
    token = t;
    _tokens.add(t);
  }

  void dispose() {
    for (final s in _subs) {
      s.cancel();
    }
    _tokens.close();
    _taps.close();
  }
}
