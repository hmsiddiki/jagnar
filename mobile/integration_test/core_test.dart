// On a phone or the emulator: the app talks to the real Rust core (mobile/rust).
// flutter test integration_test -d <device>

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:jagnar/app.dart';
import 'package:jagnar/src/links.dart';
import 'package:jagnar/src/machines.dart';
import 'package:jagnar/src/secrets.dart';
import 'package:jagnar/src/signin.dart';
import 'package:jagnar/src/rust/api/core.dart';
import 'package:jagnar/src/rust/frb_generated.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(() async => await RustLib.init());

  test('the core answers', () {
    expect(coreVersion(), isNotEmpty);
    expect(checkRelayAddress(address: ''), 'wss://relay.jagnar.com');
    expect(readPairingCode(typed: 'k7qf 29mx t4hd'), 'K7QF-29MX-T4HD');
    expect(() => readPairingCode(typed: 'K7QF'), throwsA(anything));
  });

  testWidgets('About shows the core version from Rust', (tester) async {
    final secrets = Secrets(MemoryBackend());
    await tester.pumpWidget(
      JagnarApp(coreVersion: coreVersion(), account: Account(secrets), machines: Machines(secrets)),
    );
    await tester.tap(find.byTooltip('About Jagnar'));
    await tester.pumpAndSettle();
    expect(find.text('Core ${coreVersion()}'), findsOneWidget);
  });

  // A streaming call the core cannot start ends its stream with the core's words; before, the error was lost and a
  // removed phone stayed on "Connecting…" for good.
  test('a link that cannot open ends its stream with the reason', () async {
    Future<Object?> errorOf(Stream<String> s) async {
      try {
        await s.first.timeout(const Duration(seconds: 20));
        return null;
      } catch (e) {
        return e;
      }
    }

    expect(await errorOf(openWithCore('not a pairing')), 'This kept pairing could not be read.');
    const nowhere =
        '{"relay":"ws://127.0.0.1:9","master_id":"m-test","master_name":"Test","pairing":"p-test",'
        '"key":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="}';
    final unreachable = await errorOf(openWithCore(nowhere));
    expect(unreachable, isA<String>());
    expect(unreachable as String, contains('relay'));
    expect(await errorOf(watchWithCore('m-none', 'plan_run_watch', '{}')), 'Not connected to this computer.');
  });
}
