import 'dart:io';

import 'log_entry.dart';

abstract interface class LogSink {
  void write(LogEntry entry);
  Future<void> close();
}

/// Prints to stdout (visible in `flutter run` and `adb logcat`).
class ConsoleLogSink implements LogSink {
  @override
  void write(LogEntry entry) {
    // ignore: avoid_print
    print(entry.format());
  }

  @override
  Future<void> close() async {}
}

/// Appends to a file. If the file is larger than [maxBytes] on startup it is
/// moved to `<file>.1` (one backup is kept).
class FileLogSink implements LogSink {
  FileLogSink(this.file, {this.maxBytes = 5 * 1024 * 1024}) {
    file.parent.createSync(recursive: true);
    if (file.existsSync() && file.lengthSync() > maxBytes) {
      final backup = File('${file.path}.1');
      if (backup.existsSync()) backup.deleteSync();
      file.renameSync(backup.path);
    }
    _sink = file.openWrite(mode: FileMode.append);
  }

  final File file;
  final int maxBytes;
  late final IOSink _sink;

  @override
  void write(LogEntry entry) => _sink.writeln(entry.format());

  @override
  Future<void> close() async {
    await _sink.flush();
    await _sink.close();
  }
}

/// Keeps the last [capacity] entries in memory (for an in-app log viewer).
class MemoryLogSink implements LogSink {
  MemoryLogSink({this.capacity = 1000});

  final int capacity;
  final List<LogEntry> _entries = [];

  List<LogEntry> get entries => List.unmodifiable(_entries);

  @override
  void write(LogEntry entry) {
    _entries.add(entry);
    if (_entries.length > capacity) _entries.removeAt(0);
  }

  @override
  Future<void> close() async => _entries.clear();
}
