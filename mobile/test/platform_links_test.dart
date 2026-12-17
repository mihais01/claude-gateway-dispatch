import 'package:flutter_test/flutter_test.dart';

import 'package:claude_remote_control/services/platform_links.dart';

void main() {
  test('only safe external web and mail links are allowed', () {
    expect(PlatformLinks.isAllowedUrl('https://example.com/docs?q=1'), isTrue);
    expect(PlatformLinks.isAllowedUrl('http://example.com'), isTrue);
    expect(PlatformLinks.isAllowedUrl('HTTPS://EXAMPLE.COM/path'), isTrue);
    expect(PlatformLinks.isAllowedUrl('mailto:user@example.com'), isTrue);
    expect(PlatformLinks.isAllowedUrl('mailto:user@example.com?subject=hi'), isTrue);
    expect(PlatformLinks.isAllowedUrl('  https://example.com  '), isTrue);

    for (final value in [
      null,
      '',
      '   ',
      'example.com',
      'javascript:alert(1)',
      'file:///C:/Windows/win.ini',
      'data:text/html,<script>alert(1)</script>',
      'content://example/file',
      'intent://example#Intent;end',
      'ftp://example.com/file',
      'https://',
      'https:example.com',
      'mailto:',
      '//example.com',
      'www.example.com',
      'tel:+123456',
      'sms:+123456',
      'blob:https://example.com/id',
      'claude-remote-control://session/s1',
      'https://example.com/\nnext',
    ]) {
      expect(PlatformLinks.isAllowedUrl(value), isFalse, reason: '$value');
    }
  });
}
