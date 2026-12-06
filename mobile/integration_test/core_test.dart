// On a phone or the emulator: the app talks to the real Rust core (mobile/rust).
// flutter test integration_test -d <device>

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:jagnar/app.dart';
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
}
