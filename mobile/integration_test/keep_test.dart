// On the phone (PLAN-MOBILE step 4): the Android Keystore keeps, reads and deletes; a pairing is kept for the next
// start; and the whole browser sign-in runs through the real core against a stand-in site on the phone itself (the
// tab replaced by plain requests), with every token the core renews written to the Keystore.

import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:jagnar/src/machines.dart';
import 'package:jagnar/src/rust/api/account.dart' as core;
import 'package:jagnar/src/rust/api/machines.dart';
import 'package:jagnar/src/rust/frb_generated.dart';
import 'package:jagnar/src/secrets.dart';
import 'package:jagnar/src/signin.dart';

/// A stand-in for jagnar.com's sign-in: the authorize page answers at once with a code, tokens are one-use like the
/// site's, users/me knows the access token.
class FakeSite {
  late HttpServer server;
  String challenge = '';
  String redirect = '';
  int refreshes = 0;
  String refresh = '';
  String access = '';
  bool revoked = false;

  String get url => 'http://127.0.0.1:${server.port}';

  Future<void> start() async {
    server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    server.listen((r) async {
      final body = await utf8.decodeStream(r);
      final form = body.isEmpty ? <String, String>{} : Uri.splitQueryString(body);
      final res = r.response;
      void json(int status, Object v) {
        res.statusCode = status;
        res.headers.contentType = ContentType.json;
        res.write(jsonEncode(v));
      }

      void tokens() {
        refreshes++;
        refresh = 'r$refreshes';
        access = 'a$refreshes';
        json(200, {'access_token': access, 'expires_in': 3600, 'refresh_token': refresh});
      }

      switch (r.uri.path) {
        case '/api/qlopy/oauth/authorize':
          final q = r.uri.queryParameters;
          challenge = q['code_challenge']!;
          redirect = q['redirect_uri']!;
          res.statusCode = 302;
          res.headers.set(
            'Location',
            '${q['redirect_uri']}?code=good-code&state=${Uri.encodeQueryComponent(q['state']!)}',
          );
        case '/api/qlopy/v1/oauth/token':
          if (form['grant_type'] == 'authorization_code' &&
              form['code'] == 'good-code' &&
              (form['code_verifier'] ?? '').length >= 43 &&
              challenge.isNotEmpty &&
              form['redirect_uri'] == redirect) {
            tokens();
          } else if (form['grant_type'] == 'refresh_token' && form['refresh_token'] == refresh && !revoked) {
            tokens();
          } else {
            json(400, {'error': 'invalid_grant', 'error_description': 'This sign-in is not valid.'});
          }
        case '/api/qlopy/v1/users/me':
          if (r.headers.value('authorization') == 'Bearer $access' && !revoked) {
            json(200, {'id': 7, 'name': 'Test Owner', 'email': 'owner@example.com'});
          } else {
            json(401, {'message': 'Not signed in.'});
          }
        case '/api/qlopy/v1/oauth/revoke':
          revoked = true;
          json(200, {});
        default:
          json(200, {});
      }
      await res.close();
    });
  }
}

/// The browser tab, as a plain request: the site's answer must go straight to the app's own link (which Android hands
/// to the app), never to a loopback address in the app, which Android freezes behind the browser.
Future<String> requestsTab(String url, String scheme) async {
  final req = await HttpClient().getUrl(Uri.parse(url))
    ..followRedirects = false;
  final res = await req.close();
  await res.drain<void>();
  final to = res.headers.value('location') ?? '';
  if (!to.startsWith('$scheme:')) throw StateError('the site did not answer with the app link: $to');
  return to;
}

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(() async => await RustLib.init());

  test('the Keystore stores, reads back, deletes, and reads a missing name as nothing', () async {
    final s = Secrets(KeystoreBackend());
    const name = 'machine:keystore-check';
    await s.delete(name);
    expect(await s.read(name), isNull);
    await s.write(name, 'one');
    await s.write(name, 'two');
    expect(await s.read(name), 'two');
    expect((await s.withPrefix(machinePrefix)).containsKey(name), isTrue);
    await s.delete(name);
    expect(await s.read(name), isNull);
  });

  test('a pairing is kept in the Keystore for the next start', () async {
    final s = Secrets(KeystoreBackend());
    final kept = jsonEncode({
      'relay': '',
      'master_id': 'restart-check',
      'master_name': 'Restart check',
      'pairing': 'p1',
      'key': base64Encode(List.filled(32, 7)),
    });
    final m = readKeptMachine(kept: kept);
    expect(m.keptName, 'machine:restart-check');
    await Machines(s).keep(m);
    // As the app does at start: a new list reads it back through the core.
    final again = Machines(Secrets(KeystoreBackend()));
    await again.load();
    expect(again.value.map((m) => m.name), contains('Restart check'));
  });

  test('the browser sign-in through the core: kept in the Keystore, read again at start, signed out', () async {
    final site = FakeSite();
    await site.start();
    core.accountUseSite(site: site.url, clientId: 'jagnar-test');
    final secrets = Secrets(KeystoreBackend());
    final name = '$accountPrefix${site.url}';
    await secrets.apply(name, null);

    final account = Account(secrets, openTab: requestsTab);
    await account.start();
    expect(account.value, isA<SignedOut>());
    await account.signIn();
    final state = account.value;
    expect(state, isA<SignedInAs>(), reason: '$state ${state is SignedOut ? state.why : ''}');
    expect((state as SignedInAs).who.name, 'Test Owner');
    await account.settled();
    final first = await secrets.read(name);
    expect(first, contains('"refresh":"r1"'), reason: 'the sign-in is in the Keystore');

    // Started again (as after a restart): the sign-in is read from the Keystore and still good. (Renewals writing
    // the new one-use token back are covered by account.rs's given-store test.)
    final restarted = Account(secrets, openTab: requestsTab);
    await restarted.start();
    expect(restarted.value, isA<SignedInAs>());
    await restarted.settled();

    await restarted.signOut();
    expect(site.revoked, isTrue);
    expect(await secrets.read(name), isNull);
    core.accountUseSite(site: '', clientId: '');
    await site.server.close(force: true);
  });
}
