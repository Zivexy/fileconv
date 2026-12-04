import 'dart:async';
import 'dart:io';

import 'package:converter_storage/converter_storage.dart';
import 'package:logging/logging.dart';
import 'package:path/path.dart' as p;

import 'batch_manager.dart';
import 'task_manager.dart';
import 'task_spec.dart';

/// Result of compressing one file.
class CompressionItem {
  const CompressionItem({
    required this.taskId,
    required this.inputPath,
    required this.outputPath,
    required this.status,
    required this.inputBytes,
    required this.outputBytes,
    this.note,
  });

  final String taskId;
  final String inputPath;
  final String outputPath;
  final TaskStatus status;
  final int inputBytes;

  /// 0 if there is no output (failed, cancelled or discarded).
  final int outputBytes;

  /// `no_gain` when the result was larger than the original and was discarded.
  final String? note;

  bool get discarded => note == 'no_gain';
  bool get succeeded => status == TaskStatus.succeeded && !discarded;
  int get savedBytes => succeeded ? inputBytes - outputBytes : 0;
  double get savedPercent => succeeded && inputBytes > 0 ? 100 * savedBytes / inputBytes : 0;
}

class CompressionReport {
  const CompressionReport(this.batchId, this.items);

  final String batchId;
  final List<CompressionItem> items;

  int get totalInput => items.where((i) => i.succeeded).fold(0, (a, i) => a + i.inputBytes);
  int get totalOutput => items.where((i) => i.succeeded).fold(0, (a, i) => a + i.outputBytes);
  int get savedBytes => totalInput - totalOutput;
  double get savedPercent => totalInput > 0 ? 100 * savedBytes / totalInput : 0;
  int get failed => items.where((i) => i.status == TaskStatus.failed).length;
  int get discarded => items.where((i) => i.discarded).length;
}

class CompressionBatch {
  const CompressionBatch({required this.batchId, required this.taskIds, required this.rejected});

  final String batchId;
  final List<String> taskIds;

  /// Files that were skipped, e.g. `not_compressible`, `unknown_format`, `input_missing`.
  final List<RejectedInput> rejected;
}

/// Shrinks files while keeping their format (`operation=compress` of the engines)
/// using a quality preset, and reports the savings.
///
/// Quality presets: `maximum`, `high`, `balanced`, `small`, `tiny` (see the core's
/// preset table). Metadata handling comes with the preset (`maximum`/`high` keep
/// it, smaller presets strip it); pass `options: {'metadata': 'keep'}` to override.
class CompressionManager {
  CompressionManager({
    required TaskManager tasks,
    required BatchManager batches,
    required AppDatabase database,
    required Future<String> Function(String path) detectFormat,
    required String Function(String format) extensionFor,
    required Set<String> Function() compressibleFormats,
    Logger? logger,
  })  : _tasks = tasks,
        _batches = batches,
        _db = database,
        _detect = detectFormat,
        _extensionFor = extensionFor,
        _compressible = compressibleFormats,
        _log = logger ?? Logger('CompressionManager') {
    _sub = _tasks.events.listen(_onEvent);
  }

  final TaskManager _tasks;
  final BatchManager _batches;
  final AppDatabase _db;
  final Future<String> Function(String path) _detect;
  final String Function(String format) _extensionFor;
  final Set<String> Function() _compressible;
  final Logger _log;
  late final StreamSubscription<TaskEvent> _sub;
  /// output path -> input path, for tasks whose result may be discarded.
  final Map<String, String> _discardIfLarger = {};

  Future<void> dispose() => _sub.cancel();

  /// Formats that currently have a `compress` operation (depends on installed tools).
  Set<String> get supportedFormats => _compressible();

  /// Compresses every file in [inputPaths] into [outputDir] as `<name><suffix>.<ext>`.
  ///
  /// With [discardIfLarger] an output that is not smaller than its input is deleted
  /// and the task gets the note `no_gain`.
  Future<CompressionBatch> compress({
    required List<String> inputPaths,
    String? outputDir,
    String Function(String inputPath)? outputDirFor,
    String preset = 'balanced',
    Map<String, String> options = const {},
    String suffix = '-compressed',
    bool discardIfLarger = true,
    bool overwrite = false,
    int priority = 0,
    String? label,
  }) async {
    if (outputDir == null && outputDirFor == null) {
      throw ArgumentError('either outputDir or outputDirFor is required');
    }
    final supported = _compressible();
    final rejected = <RejectedInput>[];
    final specs = <TaskSpec>[];
    final used = <String>{};

    for (final input in inputPaths) {
      final String format;
      try {
        format = await _detect(input);
      } catch (e) {
        rejected.add(RejectedInput(input, 'unknown_format', '$e'));
        continue;
      }
      if (!supported.contains(format)) {
        rejected.add(RejectedInput(input, 'not_compressible', 'No compression available for "$format"'));
        continue;
      }
      final ext = _extensionFor(format);
      var n = 0;
      final dir = outputDirFor?.call(input) ?? outputDir!;
      String candidate() => p.join(dir, '${p.basenameWithoutExtension(input)}$suffix${n == 0 ? '' : ' ($n)'}.$ext');
      while (used.contains(candidate()) || (!overwrite && File(candidate()).existsSync())) {
        n++;
      }
      final output = candidate();
      used.add(output);
      specs.add(TaskSpec(
        inputPath: input,
        outputPath: output,
        targetFormat: format,
        sourceFormat: format,
        options: {'operation': 'compress', 'quality_preset': preset, ...options},
        overwrite: overwrite,
        priority: priority,
      ));
    }

    if (specs.isEmpty) return CompressionBatch(batchId: '', taskIds: const [], rejected: rejected);

    // register before queueing: a fast task may finish before createBatch returns
    if (discardIfLarger) {
      for (final spec in specs) {
        _discardIfLarger[spec.outputPath] = spec.inputPath;
      }
    }
    final created = await _batches.createBatchFromSpecs(specs, label: label ?? 'Compression ($preset)');
    rejected.addAll(created.rejected);
    for (final r in created.rejected) {
      _discardIfLarger.removeWhere((_, input) => input == r.path);
    }
    return CompressionBatch(batchId: created.batchId, taskIds: created.taskIds, rejected: rejected);
  }

  Future<void> _onEvent(TaskEvent event) async {
    if (event is! TaskFinished || _discardIfLarger.isEmpty) return;
    final row = await _tasks.find(event.taskId);
    if (row == null) return;
    final inputPath = _discardIfLarger.remove(row.outputPath);
    if (inputPath == null || event.status != TaskStatus.succeeded) return;
    try {
      final input = await File(inputPath).length();
      final out = File(row.outputPath);
      final output = await out.length();
      if (output >= input) {
        await out.delete();
        await _db.tasksDao.annotate(
          event.taskId,
          code: 'no_gain',
          message: 'Result would be larger ($input -> $output bytes); the original is unchanged',
        );
        _log.info('Discarded ${row.outputPath}: no gain ($input -> $output)');
      }
    } on FileSystemException catch (e) {
      _log.fine('Size check skipped for ${event.taskId}: ${e.message}');
    }
  }

  /// Sizes and savings of a compression batch (reads the files, so call it when tasks are done).
  Future<CompressionReport> report(String batchId) async {
    final items = <CompressionItem>[];
    for (final t in await _db.tasksDao.batchTasks(batchId)) {
      items.add(CompressionItem(
        taskId: t.id,
        inputPath: t.inputPath,
        outputPath: t.outputPath,
        status: t.status,
        inputBytes: await _size(t.inputPath),
        outputBytes: t.status == TaskStatus.succeeded ? await _size(t.outputPath) : 0,
        note: t.status == TaskStatus.succeeded ? t.errorCode : null,
      ));
    }
    return CompressionReport(batchId, items);
  }

  Future<int> _size(String path) async {
    try {
      return await File(path).length();
    } on FileSystemException {
      return 0;
    }
  }
}
