// The phone's secret store: the pairing keys and the jagnar.com sign-in, kept in the Android Keystore
// (flutter_secure_storage) and nowhere else. Names: `machine:<master id>` for a pairing, `account:<site>` for the
// sign-in. The Rust core gets them from here when it needs them; it keeps nothing in files.

import 'package:flutter_secure_storage/flutter_secure_storage.dart';

/// Where the secrets are written. The app uses the Keystore; tests hand in a map.
abstract class SecretBackend {
  Future<String?> read(String name);
  Future<void> write(String name, String value);
  Future<void> delete(String name);
  Future<Map<String, String>> readAll();
}

/// The Android Keystore (the iPhone's Keychain later).
class KeystoreBackend implements SecretBackend {
  KeystoreBackend()
    : _s = const FlutterSecureStorage(
        // Readable only after the phone was unlocked once since it started; never synced off the phone.
        iOptions: IOSOptions(accessibility: KeychainAccessibility.first_unlock_this_device),
      );
  final FlutterSecureStorage _s;

  @override
  Future<String?> read(String name) => _s.read(key: name);
  @override
  Future<void> write(String name, String value) => _s.write(key: name, value: value);
  @override
  Future<void> delete(String name) => _s.delete(key: name);
  @override
  Future<Map<String, String>> readAll() => _s.readAll();
}

/// A store in memory (tests).
class MemoryBackend implements SecretBackend {
  final Map<String, String> items = {};
  @override
  Future<String?> read(String name) async => items[name];
  @override
  Future<void> write(String name, String value) async => items[name] = value;
  @override
  Future<void> delete(String name) async => items.remove(name);
  @override
  Future<Map<String, String>> readAll() async => Map.of(items);
}

const machinePrefix = 'machine:';
const accountPrefix = 'account:';

/// The app lock's settings: kept here, so they cannot be turned off by changing the app's files.
const lockPrefix = 'lock:';

/// The kept secrets by kind. Names are checked, so nothing else lands in the store by mistake.
class Secrets {
  Secrets(this._b);
  final SecretBackend _b;

  static void _check(String name) {
    final ok =
        (name.startsWith(machinePrefix) && name.length > machinePrefix.length) ||
        (name.startsWith(accountPrefix) && name.length > accountPrefix.length) ||
        (name.startsWith(lockPrefix) && name.length > lockPrefix.length);
    if (!ok || name.length > 400) {
      throw ArgumentError.value(name, 'name', 'not a name the secret store keeps');
    }
  }

  Future<String?> read(String name) {
    _check(name);
    return _b.read(name);
  }

  Future<void> write(String name, String value) {
    _check(name);
    if (value.isEmpty) throw ArgumentError.value(value, 'value', 'an empty secret is never kept');
    return _b.write(name, value);
  }

  Future<void> delete(String name) {
    _check(name);
    return _b.delete(name);
  }

  /// Every kept item whose name starts with [prefix], by name.
  Future<Map<String, String>> withPrefix(String prefix) async {
    final all = await _b.readAll();
    return {
      for (final e in all.entries)
        if (e.key.startsWith(prefix)) e.key: e.value,
    };
  }

  /// A change the core made to the sign-in: written, or deleted when [value] is null.
  Future<void> apply(String name, String? value) => value == null ? delete(name) : write(name, value);
}
