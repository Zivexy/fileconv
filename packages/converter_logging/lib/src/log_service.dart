import 'dart:async';

import 'package:logging/logging.dart';

import 'log_entry.dart';
import 'log_sinks.dart';

/// Central log hub. Dart `Logger`s and Rust log entries both end up here and are
/// fanned out to the configured [LogSink]s.
class LogService {
  LogService._(this._sinks, Level level) {
    Logger.root.level = level;
    _subscription = Logger.root.onRecord.listen(_onRecord);
  }

  /// Creates the service and attaches it to `Logger.root`.
  factory LogService.init({
    required List<LogSink> sinks,
    Level level = Level.INFO,
  }) =>
      LogService._(List.of(sinks), level);

  final List<LogSink> _sinks;
  late final StreamSubscription<LogRecord> _subscription;
  final _controller = StreamController<LogEntry>.broadcast();

  Level get level => Logger.root.level;
  set level(Level value) => Logger.root.level = value;

  /// Live stream of everything that passed the level filter.
  Stream<LogEntry> get stream => _controller.stream;

  Logger logger(String name) => Logger(name);

  void addSink(LogSink sink) => _sinks.add(sink);

  /// Entry point for logs produced outside `package:logging` (e.g. Rust).
  void ingest(LogEntry entry) {
    if (entry.level < level) return;
    _dispatch(entry);
  }

  void _onRecord(LogRecord r) => _dispatch(LogEntry(
        time: r.time,
        level: r.level,
        source: LogSource.dart,
        logger: r.loggerName,
        message: r.message,
        error: r.error,
        stackTrace: r.stackTrace,
      ));

  void _dispatch(LogEntry entry) {
    for (final sink in _sinks) {
      try {
        sink.write(entry);
      } catch (_) {
        // a broken sink must never break the app
      }
    }
    if (!_controller.isClosed) _controller.add(entry);
  }

  Future<void> dispose() async {
    await _subscription.cancel();
    for (final sink in _sinks) {
      await sink.close();
    }
    await _controller.close();
  }
}
