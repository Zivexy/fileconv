import 'package:converter_logging/converter_logging.dart';
import 'package:logging/logging.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('dispatches dart and rust entries, honours level', () async {
    final memory = MemoryLogSink();
    final service = LogService.init(sinks: [memory], level: Level.INFO);

    service.logger('t').info('hello');
    service.logger('t').fine('hidden');
    service.ingest(LogEntry(
      time: DateTime.now(),
      level: Level.WARNING,
      source: LogSource.rust,
      logger: 'converter_core',
      message: 'from rust',
    ));
    service.ingest(LogEntry(
      time: DateTime.now(),
      level: Level.FINE,
      source: LogSource.rust,
      logger: 'converter_core',
      message: 'too verbose',
    ));
    await Future<void>.delayed(Duration.zero);

    expect(memory.entries.map((e) => e.message), ['hello', 'from rust']);
    expect(memory.entries.last.source, LogSource.rust);
    await service.dispose();
  });
}
