import 'package:flutter/material.dart';

import '../controllers/app_controller.dart';
import '../services/api_client.dart';
import '../theme.dart';
import '../widgets/common.dart';

class PairingScreen extends StatefulWidget {
  const PairingScreen({super.key, required this.controller});

  final AppController controller;

  @override
  State<PairingScreen> createState() => _PairingScreenState();
}

class _PairingScreenState extends State<PairingScreen> {
  late final TextEditingController _urlController;
  final _codeController = TextEditingController();
  final _deviceController = TextEditingController(text: 'Android phone');
  bool _submitting = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    _urlController = TextEditingController(
      text: widget.controller.activeWorkstation?.baseUrl ?? '',
    );
  }

  @override
  void dispose() {
    _urlController.dispose();
    _codeController.dispose();
    _deviceController.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (_submitting) return;
    FocusScope.of(context).unfocus();
    setState(() {
      _submitting = true;
      _error = null;
    });
    try {
      await widget.controller.pair(
        baseUrl: _urlController.text,
        code: _codeController.text,
        deviceName: _deviceController.text,
      );
      if (mounted && Navigator.of(context).canPop()) {
        Navigator.of(context).pop(true);
      }
    } on ApiException catch (error) {
      if (mounted) setState(() => _error = error.message);
    } catch (_) {
      if (mounted) {
        setState(() => _error = 'Pairing failed. Check the URL and code, then try again.');
      }
    } finally {
      if (mounted) setState(() => _submitting = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final controller = widget.controller;
    return Scaffold(
      body: SafeArea(
        child: Center(
          child: SingleChildScrollView(
            padding: const EdgeInsets.fromLTRB(20, 28, 20, 28),
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 480),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Row(
                    children: [
                      Container(
                        width: 14,
                        height: 14,
                        decoration: BoxDecoration(
                          color: CrcPalette.of(context).brand,
                          shape: BoxShape.circle,
                        ),
                      ),
                      const SizedBox(width: 10),
                      Expanded(
                        child: Text(
                          'Claude Remote Control',
                          style: theme.textTheme.headlineSmall
                              ?.copyWith(fontWeight: FontWeight.w700),
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 6),
                  Text(
                    controller.phase == AppPhase.unauthorized
                        ? 'Pair this phone again'
                        : 'Pair this phone with your Windows workstation',
                    style: theme.textTheme.bodyMedium
                        ?.copyWith(color: scheme.onSurfaceVariant),
                  ),
                  if (controller.phase == AppPhase.unauthorized &&
                      controller.authMessage != null) ...[
                    const SizedBox(height: 14),
                    ErrorBanner(controller.authMessage!),
                  ],
                  const SizedBox(height: 18),
                  Card(
                    child: Padding(
                      padding: const EdgeInsets.all(18),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          TextField(
                            key: const Key('pairing-url'),
                            controller: _urlController,
                            keyboardType: TextInputType.url,
                            autocorrect: false,
                            enableSuggestions: false,
                            textInputAction: TextInputAction.next,
                            decoration: const InputDecoration(
                              labelText: 'Workstation URL',
                              hintText: 'http://100.x.y.z:8787',
                              helperText: 'Use the Tailscale address shown by the backend',
                              prefixIcon: Icon(Icons.lan_outlined),
                            ),
                          ),
                          const SizedBox(height: 14),
                          TextField(
                            key: const Key('pairing-code'),
                            controller: _codeController,
                            autocorrect: false,
                            enableSuggestions: false,
                            textCapitalization: TextCapitalization.characters,
                            textInputAction: TextInputAction.next,
                            maxLength: 12,
                            style: const TextStyle(
                              fontFamily: 'monospace',
                              fontSize: 20,
                              letterSpacing: 1.5,
                              fontWeight: FontWeight.w700,
                            ),
                            decoration: const InputDecoration(
                              labelText: 'Pairing code',
                              hintText: 'XXXX-XXXX',
                              counterText: '',
                              prefixIcon: Icon(Icons.key_outlined),
                            ),
                          ),
                          const SizedBox(height: 14),
                          TextField(
                            key: const Key('pairing-device'),
                            controller: _deviceController,
                            maxLength: 64,
                            textInputAction: TextInputAction.done,
                            onSubmitted: (_) => _submit(),
                            decoration: const InputDecoration(
                              labelText: 'Device name',
                              counterText: '',
                              prefixIcon: Icon(Icons.smartphone_outlined),
                            ),
                          ),
                          if (_error != null) ...[
                            const SizedBox(height: 12),
                            ErrorBanner(_error!),
                          ],
                          const SizedBox(height: 16),
                          FilledButton.icon(
                            key: const Key('pairing-submit'),
                            onPressed: _submitting ? null : _submit,
                            icon: _submitting
                                ? const SizedBox(
                                    width: 16,
                                    height: 16,
                                    child: CircularProgressIndicator(strokeWidth: 2),
                                  )
                                : const Icon(Icons.link),
                            label: Text(_submitting ? 'Pairing…' : 'Pair device'),
                            style: FilledButton.styleFrom(
                              minimumSize: const Size.fromHeight(48),
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                  const SizedBox(height: 14),
                  Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Icon(Icons.lock_outline,
                          size: 16, color: scheme.onSurfaceVariant),
                      const SizedBox(width: 8),
                      Expanded(
                        child: Text(
                          'Create a single-use code on the workstation at http://127.0.0.1:8787/. '
                          'Pair only over a private network such as Tailscale; never expose the port publicly.',
                          style: theme.textTheme.bodySmall
                              ?.copyWith(color: scheme.onSurfaceVariant),
                        ),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
