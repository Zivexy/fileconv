import 'dart:io';

enum PlatformKind { windows, linux, android, macos, ios, other }

/// Directories the app (and the Rust core) work with.
class PlatformPaths {
  const PlatformPaths({
    required this.appData,
    required this.cache,
    required this.temp,
    required this.logs,
    this.binDirs = const [],
  });

  /// Persistent data: SQLite database, settings.
  final Directory appData;

  /// Disposable data: thumbnails, detection cache.
  final Directory cache;

  /// Scratch space for running conversions.
  final Directory temp;

  final Directory logs;

  /// Directories with bundled tools (searched before `PATH` by the Rust core).
  final List<Directory> binDirs;
}

/// Everything platform-specific the Dart side needs. The Rust core has its own
/// `PlatformAdapter`; it receives these paths at initialisation.
abstract interface class PlatformAdapter {
  PlatformKind get kind;

  /// `false` on Android: engines there must use native libraries over FFI.
  bool get supportsProcessSpawn;

  Future<PlatformPaths> resolvePaths();

  /// Creates every directory in [paths] (idempotent).
  Future<void> ensureDirectories(PlatformPaths paths);
}
