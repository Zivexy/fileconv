import 'package:logging/logging.dart';

enum LogSource { dart, rust }

/// A single log line, regardless of where it came from.
class LogEntry {
  const LogEntry({
    required this.time,
    required this.level,
    required this.source,
    required this.logger,
    required this.message,
    this.error,
    this.stackTrace,
  });

  final DateTime time;
  final Level level;
  final LogSource source;
  final String logger;
  final String message;
  final Object? error;
  final StackTrace? stackTrace;

  String format() {
    final b = StringBuffer()
      ..write(time.toIso8601String())
      ..write(' ')
      ..write(level.name.padRight(7))
      ..write(' [')
      ..write(source.name)
      ..write('/')
      ..write(logger)
      ..write('] ')
      ..write(message);
    if (error != null) b.write(' | error: $error');
    if (stackTrace != null) b.write('\n$stackTrace');
    return b.toString();
  }
}
