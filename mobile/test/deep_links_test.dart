import 'package:flutter_test/flutter_test.dart';

import 'package:claude_remote_control/services/deep_links.dart';

void main() {
  test('parses session and interaction deep links', () {
    final session = parseDeepLink(Uri.parse('claude-remote-control://session/abc-123'));
    expect(session?.sessionId, 'abc-123');
    expect(session?.interactionId, isNull);

    final permission = parseDeepLink(
      Uri.parse('claude-remote-control://session/abc-123?interaction=int-9'),
    );
    expect(permission?.sessionId, 'abc-123');
    expect(permission?.interactionId, 'int-9');

    final encoded = parseDeepLink(
      Uri.parse('claude-remote-control://session/a%20b%2Fc?interaction=x%2Fy'),
    );
    expect(encoded?.sessionId, 'a b/c');
    expect(encoded?.interactionId, 'x/y');
  });

  test('rejects invalid deep links', () {
    expect(parseDeepLink(Uri.parse('https://example.invalid/session/abc')), isNull);
    expect(parseDeepLink(Uri.parse('claude-remote-control://other/abc')), isNull);
    expect(parseDeepLink(Uri.parse('claude-remote-control://session/')), isNull);
    expect(parseDeepLink(Uri.parse('claude-remote-control://session')), isNull);
  });
}
