import 'dart:async';

import 'package:app_links/app_links.dart';

class DeepLinkTarget {
  const DeepLinkTarget({required this.sessionId, this.interactionId});

  final String sessionId;
  final String? interactionId;
}

/// Parses `claude-remote-control://session/<sessionId>?interaction=<id>`.
/// Links never carry authorization; opening a link only navigates after the
/// app is already paired and authenticated.
DeepLinkTarget? parseDeepLink(Uri uri) {
  if (uri.scheme != 'claude-remote-control' || uri.host != 'session') {
    return null;
  }
  if (uri.pathSegments.isEmpty) return null;
  final sessionId = uri.pathSegments.first.trim();
  if (sessionId.isEmpty) return null;
  final interaction = uri.queryParameters['interaction']?.trim();
  return DeepLinkTarget(
    sessionId: sessionId,
    interactionId: (interaction == null || interaction.isEmpty) ? null : interaction,
  );
}

abstract class DeepLinkService {
  Future<Uri?> getInitialLink();
  Stream<Uri> get links;
  Future<void> dispose();
}

class AppLinksDeepLinkService implements DeepLinkService {
  final AppLinks _appLinks = AppLinks();

  @override
  Future<Uri?> getInitialLink() async {
    try {
      return await _appLinks.getInitialLink();
    } catch (_) {
      return null;
    }
  }

  @override
  Stream<Uri> get links {
    try {
      return _appLinks.uriLinkStream.handleError((Object _) {});
    } catch (_) {
      return const Stream<Uri>.empty();
    }
  }

  @override
  Future<void> dispose() async {}
}
