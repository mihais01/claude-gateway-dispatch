import 'package:flutter/services.dart';

abstract class PlatformLinks {
  static PlatformLinks instance = MethodChannelPlatformLinks();

  /// Allows only external web/email links; rejects file/content/intent/custom schemes.
  static bool isAllowedUrl(String? raw) {
    final value = raw?.trim() ?? '';
    if (value.isEmpty || value.length > 4096) return false;
    if (RegExp(r'[\x00-\x1F\x7F]').hasMatch(value)) return false;
    final uri = Uri.tryParse(value);
    if (uri == null) return false;
    switch (uri.scheme.toLowerCase()) {
      case 'http':
      case 'https':
        return uri.hasAuthority && uri.host.isNotEmpty;
      case 'mailto':
        return uri.path.isNotEmpty;
      default:
        return false;
    }
  }

  Future<bool> openUrl(String url);
}

class MethodChannelPlatformLinks implements PlatformLinks {
  static const _channel = MethodChannel('claude_remote_control/links');

  @override
  Future<bool> openUrl(String url) async {
    final opened = await _channel.invokeMethod<bool>('openUrl', {
      'url': url,
    });
    return opened == true;
  }
}
