import 'package:flutter/material.dart';

import 'app_scope.dart';
import 'controllers/app_controller.dart';
import 'screens/home_shell.dart';
import 'screens/pairing_screen.dart';
import 'theme.dart';

class CrcApp extends StatelessWidget {
  const CrcApp({super.key, required this.controller});

  final AppController controller;

  @override
  Widget build(BuildContext context) {
    return AppScope(
      controller: controller,
      child: ListenableBuilder(
        listenable: controller,
        builder: (context, _) {
          final Widget home = switch (controller.phase) {
            AppPhase.loading => const Scaffold(
                body: Center(child: CircularProgressIndicator()),
              ),
            AppPhase.needsPairing || AppPhase.unauthorized => PairingScreen(
                controller: controller,
              ),
            AppPhase.ready => const HomeShell(),
          };
          return MaterialApp(
            title: 'Claude Remote Control',
            debugShowCheckedModeBanner: false,
            theme: CrcTheme.light(),
            darkTheme: CrcTheme.dark(),
            themeMode: controller.themeMode,
            home: home,
          );
        },
      ),
    );
  }
}
