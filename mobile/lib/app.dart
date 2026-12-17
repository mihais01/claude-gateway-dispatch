import 'dart:async';

import 'package:flutter/material.dart';

import 'app_scope.dart';
import 'controllers/app_controller.dart';
import 'screens/home_shell.dart';
import 'screens/pairing_screen.dart';
import 'screens/permission_screen.dart';
import 'screens/session_screen.dart';
import 'services/deep_links.dart';
import 'theme.dart';

class CrcApp extends StatefulWidget {
  const CrcApp({super.key, required this.controller, this.deepLinks});

  final AppController controller;
  final DeepLinkService? deepLinks;

  @override
  State<CrcApp> createState() => _CrcAppState();
}

class _CrcAppState extends State<CrcApp> {
  final _navigatorKey = GlobalKey<NavigatorState>();
  late final DeepLinkService _deepLinks;
  StreamSubscription<Uri>? _linkSubscription;
  DeepLinkTarget? _pendingTarget;

  @override
  void initState() {
    super.initState();
    _deepLinks = widget.deepLinks ?? AppLinksDeepLinkService();
    try {
      _linkSubscription = _deepLinks.links.listen(_handleLinkUri);
    } catch (_) {
      _linkSubscription = null;
    }
    _deepLinks.getInitialLink().then((uri) {
      if (uri != null && mounted) _handleLinkUri(uri);
    }).catchError((_) {});
  }

  void _handleLinkUri(Uri uri) {
    final target = parseDeepLink(uri);
    if (target == null) return;
    _pendingTarget = target;
    _tryOpenPendingLink();
  }

  void _tryOpenPendingLink() {
    final target = _pendingTarget;
    if (target == null || widget.controller.phase != AppPhase.ready) return;
    final navigator = _navigatorKey.currentState;
    if (navigator == null) return;
    _pendingTarget = null;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      final current = _navigatorKey.currentState;
      if (current == null) return;
      current.push(
        MaterialPageRoute<void>(
          builder: (_) => SessionScreen(sessionId: target.sessionId),
        ),
      );
      if (target.interactionId != null) {
        current.push(
          MaterialPageRoute<void>(
            builder: (_) => PermissionScreen(interactionId: target.interactionId!),
          ),
        );
      }
    });
  }

  @override
  void dispose() {
    _linkSubscription?.cancel();
    unawaited(_deepLinks.dispose());
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AppScope(
      controller: widget.controller,
      child: ListenableBuilder(
        listenable: widget.controller,
        builder: (context, _) {
          final Widget home = switch (widget.controller.phase) {
            AppPhase.loading => const Scaffold(
                body: Center(child: CircularProgressIndicator()),
              ),
            AppPhase.needsPairing || AppPhase.unauthorized => PairingScreen(
                controller: widget.controller,
              ),
            AppPhase.ready => const HomeShell(),
          };
          _tryOpenPendingLink();
          return MaterialApp(
            navigatorKey: _navigatorKey,
            title: 'Claude Remote Control',
            debugShowCheckedModeBanner: false,
            theme: CrcTheme.light(),
            darkTheme: CrcTheme.dark(),
            themeMode: widget.controller.themeMode,
            home: home,
          );
        },
      ),
    );
  }
}
