String formatRelative(DateTime time, {DateTime? now}) {
  final current = now ?? DateTime.now();
  final diff = current.difference(time);
  if (diff.isNegative) return 'just now';
  if (diff.inSeconds < 60) return '${diff.inSeconds}s ago';
  if (diff.inMinutes < 60) return '${diff.inMinutes}m ago';
  if (diff.inHours < 24) return '${diff.inHours}h ago';
  if (diff.inDays < 7) return '${diff.inDays}d ago';
  return '${time.year}-${time.month.toString().padLeft(2, '0')}-${time.day.toString().padLeft(2, '0')}';
}

String formatRemaining(DateTime expiresAt, {DateTime? now}) {
  final current = now ?? DateTime.now();
  final diff = expiresAt.difference(current);
  if (diff.inSeconds <= 0) return 'expired';
  if (diff.inSeconds < 60) return '${diff.inSeconds}s left';
  if (diff.inMinutes < 60) {
    final seconds = diff.inSeconds % 60;
    return '${diff.inMinutes}m ${seconds}s left';
  }
  final minutes = diff.inMinutes % 60;
  return '${diff.inHours}h ${minutes}m left';
}

String formatClock(DateTime time) {
  return '${time.hour.toString().padLeft(2, '0')}:${time.minute.toString().padLeft(2, '0')}';
}

String formatUptime(int milliseconds) {
  final seconds = milliseconds ~/ 1000;
  if (seconds < 60) return '${seconds}s';
  if (seconds < 3600) return '${seconds ~/ 60}m';
  if (seconds < 86400) {
    return '${seconds ~/ 3600}h ${(seconds % 3600) ~/ 60}m';
  }
  return '${seconds ~/ 86400}d ${(seconds % 86400) ~/ 3600}h';
}

String formatTimeOfDay(int minutes) {
  final hour = (minutes ~/ 60) % 24;
  final minute = minutes % 60;
  return '${hour.toString().padLeft(2, '0')}:${minute.toString().padLeft(2, '0')}';
}
