import 'dart:async';
import 'dart:io';

import 'package:converter_bridge/converter_bridge.dart';
import 'package:converter_logging/converter_logging.dart';
import 'package:converter_platform/converter_platform.dart';
import 'package:converter_preview/converter_preview.dart';
import 'package:converter_storage/converter_storage.dart';
import 'package:converter_tasks/converter_tasks.dart';
import 'package:flutter/foundation.dart';
import 'package:logging/logging.dart';
import 'package:path/path.dart' as p;

import 'application/android_downloads_exporter.dart';
import 'application/export_manager.dart';

/// Everything created at startup and shared by the app.
/// (Replace with a DI container such as Riverpod / get_it when the app grows.)
class AppContainer {
  AppContainer({
    required this.platform,
    required this.paths,
    required this.logs,
    required this.engine,
    required this.database,
    required this.tasks,
    required this.batches,
    required this.compression,
    required this.previews,
    this.exports,
  });

  final PlatformAdapter platform;
  final PlatformPaths paths;
  final LogService logs;
  final ConverterEngine engine;
  final AppDatabase database;
  final TaskManager tasks;
  final BatchManager batches;
  final CompressionManager compression;
  final PreviewCache previews;

  /// Copies results to a place the user can reach (Android only, `null` elsewhere).
  final ExportManager? exports;

  /// Default folder for conversion results.
  Directory get outputDir => Directory(p.join(paths.appData.path, 'converted'));
}

Future<AppContainer> bootstrap() async {
  // 1. Platform paths
  const platform = IoPlatformAdapter();
  final paths = await platform.resolvePaths();
  await platform.ensureDirectories(paths);

  // 2. Logging (Dart + Rust share one pipeline)
  final logs = LogService.init(
    sinks: [
      ConsoleLogSink(),
      FileLogSink(File(p.join(paths.logs.path, 'app.log'))),
    ],
    level: kDebugMode ? Level.ALL : Level.INFO,
  );
  final log = logs.logger('bootstrap');

  FlutterError.onError = (details) {
    log.severe('Flutter error', details.exception, details.stack);
  };
  PlatformDispatcher.instance.onError = (error, stack) {
    log.severe('Uncaught error', error, stack);
    return true;
  };

  log.info('Starting on ${platform.kind.name}');

  // 3. Rust core through flutter_rust_bridge
  final engine = await ConverterEngine.initialize(paths: paths, logs: logs);
  final available = engine.engines.where((e) => e.available).map((e) => e.id).join(', ');
  log.info('Core ready: ${engine.formats.length} formats, '
      '${engine.engines.length} engines (available: $available)');

  // 4. Storage
  final database = AppDatabase.open(File(p.join(paths.appData.path, 'converter.sqlite')));

  // 5. Task management (recovers interrupted tasks on start)
  final tasks = TaskManager(
    database: database,
    gateway: EngineGateway(engine),
    maxConcurrent: (Platform.numberOfProcessors ~/ 2).clamp(1, 4),
    logger: logs.logger('tasks'),
  );
  await tasks.start();

  String extensionFor(String format) {
    final f = format.trim().toLowerCase();
    for (final info in engine.formats) {
      if (info.id == f || info.extensions.contains(f)) return info.extensions.first;
    }
    return f;
  }

  final batches = BatchManager(tasks: tasks, database: database, extensionFor: extensionFor);

  final compression = CompressionManager(
    tasks: tasks,
    batches: batches,
    database: database,
    detectFormat: (path) async => (await engine.detectFormat(path)).format,
    extensionFor: extensionFor,
    // depends on which tools are installed, so evaluated on demand
    compressibleFormats: () => {
      for (final e in engine.engines)
        if (e.available)
          for (final o in e.operations)
            if (o.name == 'compress') o.format,
    },
  );

  final previews = PreviewCache(
    database: database,
    gateway: EngineThumbnailGateway(engine),
    directory: Directory(p.join(paths.cache.path, 'thumbnails')),
  );
  unawaited(previews.prune()); // keep the cache folder bounded

  // On Android the app's output folder is private: results are copied to Download/FileConverter.
  String? mimeFor(String path) {
    final ext = p.extension(path).replaceFirst('.', '').toLowerCase();
    for (final f in engine.formats) {
      if (f.extensions.contains(ext)) return f.mimeTypes.isEmpty ? null : f.mimeTypes.first;
    }
    return null;
  }

  final exports = Platform.isAndroid
      ? ExportManager(database: database, exporter: const AndroidDownloadsExporter(), mimeFor: mimeFor)
      : null;

  return AppContainer(
    platform: platform,
    paths: paths,
    logs: logs,
    engine: engine,
    database: database,
    tasks: tasks,
    batches: batches,
    compression: compression,
    previews: previews,
    exports: exports,
  );
}
