import 'package:flutter/widgets.dart';

import 'app.dart';
import 'controllers/app_controller.dart';
import 'services/realtime_client.dart';
import 'services/storage.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  final controller = AppController(
    credentials: SecureCredentialStore(),
    preferences: SharedPreferencesStore(),
    realtimeFactory: WebSocketRealtimeClient.new,
  );
  await controller.init();
  runApp(CrcApp(controller: controller));
}
