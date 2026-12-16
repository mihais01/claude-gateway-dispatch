import 'dart:convert';

import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// Secure credential persistence. Tokens must never be written to shared prefs.
abstract class CredentialStore {
  Future<String?> readToken(String workstationId);
  Future<void> writeToken(String workstationId, String token);
  Future<void> deleteToken(String workstationId);
}

class SecureCredentialStore implements CredentialStore {
  SecureCredentialStore([FlutterSecureStorage? storage])
      : _storage = storage ?? const FlutterSecureStorage();

  final FlutterSecureStorage _storage;

  static String _keyFor(String workstationId) {
    final encoded = base64Url.encode(utf8.encode(workstationId)).replaceAll('=', '');
    return 'crc_token_$encoded';
  }

  @override
  Future<String?> readToken(String workstationId) async {
    return _storage.read(key: _keyFor(workstationId));
  }

  @override
  Future<void> writeToken(String workstationId, String token) async {
    await _storage.write(key: _keyFor(workstationId), value: token);
  }

  @override
  Future<void> deleteToken(String workstationId) async {
    await _storage.delete(key: _keyFor(workstationId));
  }
}

/// Non-sensitive local preferences and drafts.
abstract class PreferencesStore {
  Future<String?> getString(String key);
  Future<void> setString(String key, String value);
  Future<void> remove(String key);
}

class SharedPreferencesStore implements PreferencesStore {
  SharedPreferencesStore([SharedPreferencesAsync? preferences])
      : _preferences = preferences ?? SharedPreferencesAsync();

  final SharedPreferencesAsync _preferences;

  @override
  Future<String?> getString(String key) => _preferences.getString(key);

  @override
  Future<void> setString(String key, String value) =>
      _preferences.setString(key, value);

  @override
  Future<void> remove(String key) => _preferences.remove(key);
}
