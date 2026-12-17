import 'package:flutter/services.dart';

class PickedFile {
  const PickedFile({
    required this.path,
    required this.name,
    required this.mime,
    required this.size,
  });

  final String path;
  final String name;
  final String mime;
  final int size;
}

abstract class PlatformFiles {
  static PlatformFiles instance = MethodChannelPlatformFiles();

  Future<List<PickedFile>> pick({required bool imagesOnly});

  Future<bool> saveBytes({
    required String name,
    required String mime,
    required Uint8List bytes,
  });
}

class MethodChannelPlatformFiles implements PlatformFiles {
  static const _channel = MethodChannel('claude_remote_control/files');

  @override
  Future<List<PickedFile>> pick({required bool imagesOnly}) async {
    final raw = await _channel.invokeMethod<List<dynamic>>('pick', {
      'imagesOnly': imagesOnly,
    });
    if (raw == null) return const [];
    return raw.whereType<Map>().map((item) {
      final map = item.map((key, value) => MapEntry(key.toString(), value));
      return PickedFile(
        path: map['path']?.toString() ?? '',
        name: map['name']?.toString() ?? 'file',
        mime: map['mime']?.toString() ?? 'application/octet-stream',
        size: (map['size'] as num?)?.toInt() ?? 0,
      );
    }).where((item) => item.path.isNotEmpty).toList(growable: false);
  }

  @override
  Future<bool> saveBytes({
    required String name,
    required String mime,
    required Uint8List bytes,
  }) async {
    final saved = await _channel.invokeMethod<bool>('saveBytes', {
      'name': name,
      'mime': mime,
      'bytes': bytes,
    });
    return saved == true;
  }
}
