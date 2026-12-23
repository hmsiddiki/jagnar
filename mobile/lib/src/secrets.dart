// The phone's secret store: the pairing keys and the jagnar.com sign-in, kept in the Android Keystore
// (flutter_secure_storage) and nowhere else. Names: `machine:<master id>` for a pairing, `account:<site>` for the
// sign-in, `device:` for this phone's own device key and the account devices it trusts, `lock:` for the app lock,
// `phone:` for this phone's id and name on the account. The Rust core gets them from here when it needs them; it keeps
// nothing in files.

import 'dart:math';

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

/// This phone's device key pair and what it trusts (`device:key`, `device:trust`): made and changed by the core only.
const devicePrefix = 'device:';

/// The app lock's settings: kept here, so they cannot be turned off by changing the app's files.
const lockPrefix = 'lock:';

/// This phone's own id on the Jagnar account and the name it gives itself there (`phone:id`, `phone:name`).
const phonePrefix = 'phone:';

/// This phone's own small choices (the chat's text size): not secret, kept here so the phone needs no second store.
const prefPrefix = 'pref:';

/// The kept secrets by kind. Names are checked, so nothing else lands in the store by mistake.
class Secrets {
  Secrets(this._b);
  final SecretBackend _b;

  static void _check(String name) {
    final ok =
        (name.startsWith(machinePrefix) && name.length > machinePrefix.length) ||
        (name.startsWith(accountPrefix) && name.length > accountPrefix.length) ||
        (name.startsWith(devicePrefix) && name.length > devicePrefix.length) ||
        (name.startsWith(lockPrefix) && name.length > lockPrefix.length) ||
        (name.startsWith(phonePrefix) && name.length > phonePrefix.length) ||
        (name.startsWith(prefPrefix) && name.length > prefPrefix.length);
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

  /// This phone's lasting id on the Jagnar account: made once (random), then kept. It goes with every pairing and with
  /// the phone's row on jagnar.com, so removing the phone there tells its computers to remove it too.
  Future<String> phoneId() async {
    final kept = await read('${phonePrefix}id');
    if (kept != null && kept.isNotEmpty) return kept;
    final r = Random.secure();
    final id = 'ph-${List.generate(12, (_) => r.nextInt(256).toRadixString(16).padLeft(2, '0')).join()}';
    await write('${phonePrefix}id', id);
    return id;
  }

  /// The name this phone last gave itself when pairing (how jagnar.com lists it), or null.
  Future<String?> phoneName() => read('${phonePrefix}name');

  Future<void> keepPhoneName(String name) =>
      name.trim().isEmpty ? Future.value() : write('${phonePrefix}name', name.trim());

  /// A change the core made to the sign-in: written, or deleted when [value] is null.
  Future<void> apply(String name, String? value) => value == null ? delete(name) : write(name, value);
}
