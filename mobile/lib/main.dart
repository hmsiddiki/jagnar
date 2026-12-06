import 'package:material_ui/material_ui.dart';

import 'app.dart';
import 'src/machines.dart';
import 'src/rust/api/core.dart';
import 'src/rust/frb_generated.dart';
import 'src/secrets.dart';
import 'src/signin.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  final secrets = Secrets(KeystoreBackend());
  final machines = Machines(secrets);
  final account = Account(secrets);
  runApp(JagnarApp(coreVersion: coreVersion(), account: account, machines: machines));
  // Both read the Keystore; the screens fill in when they are done.
  await machines.load();
  await account.start();
}
