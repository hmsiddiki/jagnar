// The jagnar.com sign-in on the phone. The Rust core does the OAuth work (PKCE, the token trade, renewals) with the
// desktop's own code; this side keeps what it hands back in the secret store and opens the browser tab.
//
// The tab opens the site's sign-in page. The site answers with the app's own link dev.jagnar.mobile:/signed-in (the
// address registered for Jagnar), which closes the tab and brings the app back with the link; the core reads the code
// from it. Not a loopback address: Android freezes an app while the browser is in front, so nothing could answer.

import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter_web_auth_2/flutter_web_auth_2.dart';
import 'package:material_ui/material_ui.dart';

import 'rust/api/account.dart' as core;
import 'secrets.dart';

/// What the app shows about the sign-in.
sealed class SignInState {
  const SignInState();
}

class SignedOut extends SignInState {
  const SignedOut([this.why]);

  /// Why, when the site ended it or a sign-in failed.
  final String? why;
}

class SigningIn extends SignInState {
  const SigningIn();
}

/// A sign-in is kept, but the site could not be asked (offline).
class Unreached extends SignInState {
  const Unreached(this.why);
  final String why;
}

class SignedInAs extends SignInState {
  const SignedInAs(this.who);
  final core.SignedIn who;
}

/// Tells the site who this phone is: its name, its account id and the app's version (tests hand in their own).
typedef ReportPhone = Future<void> Function(String name, String phoneId, String version);

Future<void> reportWithCore(String name, String phoneId, String version) =>
    core.accountReport(name: name, phoneId: phoneId, version: version);

/// Opens the sign-in address in a browser tab and waits for the app's link (tests hand in their own).
typedef OpenTab = Future<String> Function(String url, String scheme);

Future<String> browserTab(String url, String scheme) =>
    FlutterWebAuth2.authenticate(url: url, callbackUrlScheme: scheme);

class Account extends ValueNotifier<SignInState> {
  Account(this._secrets, {OpenTab? openTab, ReportPhone? report, this.version = ''})
    : _openTab = openTab ?? browserTab,
      _report = report ?? reportWithCore,
      super(const SignedOut());

  final Secrets _secrets;
  final OpenTab _openTab;
  final ReportPhone _report;

  /// The app's version, as the phone's row on jagnar.com shows it.
  final String version;
  StreamSubscription<core.KeptChange>? _changes;
  Future<void> _writing = Future.value();

  /// After this phone told the site who it is (its device keys with it): the account's devices are looked at then
  /// (PLAN-ACCOUNT-DEVICES 8), so a new phone shows up on the computers' cards at once.
  Future<void> Function()? afterReport;

  /// At start, once the core has a kept sign-in and before the site is asked: the account's devices of the last time
  /// are shown.
  Future<void> Function()? whenKept;

  /// Hands the kept sign-in (and this phone's device key and trust) to the core and writes back every change it
  /// makes; then asks the site who is signed in (a kept sign-in shows at once, before the site answers).
  Future<void> start() async {
    final kept = {...await _secrets.withPrefix(accountPrefix), ...await _secrets.withPrefix(devicePrefix)};
    final ready = Completer<void>();
    _changes = core
        .accountKeep(
          kept: [for (final e in kept.entries) core.KeptItem(name: e.key, value: e.value)],
        )
        .listen((c) {
          if (c.name.isEmpty) {
            if (!ready.isCompleted) ready.complete();
            return;
          }
          // One write after the other, in the order the core made them (a renewed token replaces the one before).
          _writing = _writing.then((_) => _secrets.apply(c.name, c.value)).catchError((_) {});
        });
    await ready.future;
    if (!core.accountIsKept()) return;
    await whenKept?.call();
    await refresh();
  }

  /// Asks the site who is signed in.
  Future<void> refresh() async {
    try {
      value = SignedInAs(await core.accountMe());
      await _reportPhone();
    } catch (e) {
      final why = _text(e);
      // Offline: the kept sign-in stays; only the site's own "no" signs the phone out.
      value = core.accountIsKept() ? Unreached(why) : SignedOut(why == 'Not signed in.' ? null : why);
      // The devices are looked at all the same: that look is made again until it gets through.
      if (value is Unreached) {
        try {
          await afterReport?.call();
        } catch (_) {}
      }
    }
  }

  /// The browser sign-in, start to end.
  Future<void> signIn() async {
    if (value is SigningIn) return;
    value = const SigningIn();
    try {
      final start = await core.accountBegin();
      final String link;
      try {
        link = await _openTab(start.url, Uri.parse(core.accountAppLink()).scheme);
      } on PlatformException {
        // The tab was closed before the site answered.
        value = const SignedOut();
        return;
      }
      final code = core.accountCode(link: link, state: start.state);
      value = SignedInAs(await core.accountFinish(state: start.state, code: code));
      await _reportPhone();
    } catch (e) {
      value = SignedOut(_text(e));
    }
  }

  /// Lists this phone on the account's devices page as a phone, by its id: how a lost phone is removed from every
  /// computer at once. A failure here changes nothing on screen (the next start tries again).
  Future<void> _reportPhone() async {
    try {
      final name = await _secrets.phoneName() ?? 'Android phone';
      await _report(name, await _secrets.phoneId(), version);
    } catch (_) {}
    try {
      await afterReport?.call();
    } catch (_) {}
  }

  Future<void> signOut() async {
    try {
      await core.accountSignOut();
    } catch (_) {
      // Forgotten here in any case.
    }
    await _writing;
    value = const SignedOut();
  }

  /// Waits until every change the core made is in the secret store (tests, and before the app goes away).
  Future<void> settled() => _writing;

  @override
  void dispose() {
    _changes?.cancel();
    super.dispose();
  }

  static String _text(Object e) => e is String ? e : e.toString();
}
