import 'dart:async';
import 'dart:convert';

import 'package:web_socket_channel/io.dart';
import 'package:web_socket_channel/web_socket_channel.dart';

import '../models/models.dart';

enum RealtimeConnectionState { disconnected, connecting, connected, revoked }

sealed class RealtimeMessage {
  const RealtimeMessage();
}

class SnapshotMessage extends RealtimeMessage {
  const SnapshotMessage(this.snapshot);
  final Snapshot snapshot;
}

class RealtimeEventMessage extends RealtimeMessage {
  const RealtimeEventMessage(this.event);
  final EventRecord event;
}

class RealtimePingMessage extends RealtimeMessage {
  const RealtimePingMessage();
}

class RealtimePongMessage extends RealtimeMessage {
  const RealtimePongMessage();
}

class RealtimeRevokedMessage extends RealtimeMessage {
  const RealtimeRevokedMessage();
}

abstract class RealtimeClient {
  Stream<RealtimeMessage> get messages;
  Stream<RealtimeConnectionState> get states;
  RealtimeConnectionState get state;
  void connect({required String baseUrl, required String token, required int since});
  void disconnect({bool notify = false});
  void sendPing();
  Future<void> dispose();
}

class WebSocketRealtimeClient implements RealtimeClient {
  final _messages = StreamController<RealtimeMessage>.broadcast();
  final _states = StreamController<RealtimeConnectionState>.broadcast();
  WebSocketChannel? _channel;
  StreamSubscription<dynamic>? _subscription;
  RealtimeConnectionState _state = RealtimeConnectionState.disconnected;
  int _generation = 0;
  bool _disposed = false;

  @override
  Stream<RealtimeMessage> get messages => _messages.stream;

  @override
  Stream<RealtimeConnectionState> get states => _states.stream;

  @override
  RealtimeConnectionState get state => _state;

  void _setState(RealtimeConnectionState next) {
    if (_state == next || _disposed) return;
    _state = next;
    if (!_states.isClosed) _states.add(next);
  }

  static Uri _wsUri(String baseUrl, int since) {
    final httpUri = Uri.parse(baseUrl);
    final scheme = httpUri.scheme == 'https' ? 'wss' : 'ws';
    return httpUri.replace(
      scheme: scheme,
      path: '/api/v1/ws',
      queryParameters: {'since': since.toString()},
    );
  }

  @override
  void connect({required String baseUrl, required String token, required int since}) {
    if (_disposed) return;
    final generation = ++_generation;
    _closeChannel();
    _setState(RealtimeConnectionState.connecting);
    try {
      final channel = IOWebSocketChannel.connect(
        _wsUri(baseUrl, since),
        headers: {'Authorization': 'Bearer $token'},
        connectTimeout: const Duration(seconds: 8),
      );
      _channel = channel;
      channel.ready.then((_) {
        if (generation == _generation && !_disposed) {
          _setState(RealtimeConnectionState.connected);
        }
      }).catchError((_) {
        if (generation == _generation) _handleDisconnect(generation);
      });
      _subscription = channel.stream.listen(
        (data) => _onData(generation, data),
        onError: (_) => _handleDisconnect(generation),
        onDone: () => _handleDisconnect(generation),
        cancelOnError: true,
      );
    } catch (_) {
      _handleDisconnect(generation);
    }
  }

  void _onData(int generation, dynamic data) {
    if (generation != _generation || _disposed) return;
    if (data is! String) return;
    Map<String, dynamic> map;
    try {
      final decoded = jsonDecode(data);
      if (decoded is! Map) return;
      map = decoded.map((key, value) => MapEntry(key.toString(), value));
    } catch (_) {
      return;
    }
    switch (map['type']) {
      case 'snapshot':
        _messages.add(SnapshotMessage(Snapshot.fromJson(map)));
      case 'event':
        final event = map['event'];
        if (event is Map) {
          final mapEvent = event.map((key, value) => MapEntry(key.toString(), value));
          _messages.add(RealtimeEventMessage(EventRecord.fromJson(mapEvent)));
        }
      case 'ping':
        _messages.add(const RealtimePingMessage());
      case 'pong':
        _messages.add(const RealtimePongMessage());
      case 'revoked':
        _generation++;
        _closeChannel();
        _setState(RealtimeConnectionState.revoked);
        _messages.add(const RealtimeRevokedMessage());
    }
  }

  void _handleDisconnect(int generation) {
    if (generation != _generation || _disposed) return;
    _generation++;
    _closeChannel();
    _setState(RealtimeConnectionState.disconnected);
  }

  void _closeChannel() {
    final subscription = _subscription;
    _subscription = null;
    subscription?.cancel();
    final channel = _channel;
    _channel = null;
    channel?.sink.close();
  }

  @override
  void disconnect({bool notify = false}) {
    _generation++;
    _closeChannel();
    if (notify) {
      _setState(RealtimeConnectionState.disconnected);
    } else if (_state != RealtimeConnectionState.revoked) {
      _state = RealtimeConnectionState.disconnected;
    }
  }

  @override
  void sendPing() {
    final channel = _channel;
    if (channel == null) return;
    try {
      channel.sink.add(jsonEncode({'type': 'ping'}));
    } catch (_) {
      // Reconnect logic handles dead sockets.
    }
  }

  @override
  Future<void> dispose() async {
    if (_disposed) return;
    _disposed = true;
    _generation++;
    _closeChannel();
    await _messages.close();
    await _states.close();
  }
}
