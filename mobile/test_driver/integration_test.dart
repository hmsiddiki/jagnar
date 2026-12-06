// Runs an integration test with `flutter drive`, which leaves the app and its data on the phone afterwards (the
// restart check: the real app is then started over what the test kept).
import 'package:integration_test/integration_test_driver.dart';

Future<void> main() => integrationDriver();
