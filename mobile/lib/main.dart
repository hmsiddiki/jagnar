import 'package:material_ui/material_ui.dart';

import 'app.dart';
import 'src/devices.dart';
import 'src/lock.dart';
import 'src/machines.dart';
import 'src/push.dart';
import 'src/rust/api/core.dart';
import 'src/rust/frb_generated.dart';
import 'src/secrets.dart';
import 'src/signin.dart';
import 'src/text_size.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  final secrets = Secrets(KeystoreBackend());
  final machines = Machines(secrets);
  final account = Account(secrets, version: coreVersion());
  // The account's devices are looked at once the phone told the site who it is (its device keys with it).
  final devices = YourDevices(secrets: secrets);
  account.whenKept = devices.showKept;
  account.afterReport = devices.refresh;
  final lock = AppLock(secrets);
  final push = Push(FirebasePush(buildOptions()));
  ChatTextSize.instance = ChatTextSize(secrets);
  runApp(
    JagnarApp(
      coreVersion: coreVersion(),
      account: account,
      machines: machines,
      lock: lock,
      push: push,
      devices: devices,
    ),
  );
  // All read the Keystore; nothing shows until the lock is read, and the screens fill in when they are done.
  await lock.load();
  await ChatTextSize.instance.load();
  await machines.load();
  await account.start();
  // Asks for notifications once; the token goes to each paired computer as its link comes up.
  await push.start();
}
