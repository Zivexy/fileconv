import 'dart:async';
import 'dart:io';

import 'package:converter_bridge/converter_bridge.dart';
import 'package:converter_storage/converter_storage.dart';
import 'package:path/path.dart' as p;

import 'ids.dart';
import 'task_manager.dart';
import 'task_spec.dart';

class RejectedInput {
  const RejectedInput(this.path, this.code, this.reason);
  final String path;
  final String code;
  final String reason;
}

class BatchCreationResult {
  const BatchCreationResult({
    required this.batchId,
    required this.taskIds,
    required this.rejected,
  });

  final String batchId;
  final List<String> taskIds;

  /// Inputs that failed validation (missing file, output exists, ...).
  final List<RejectedInput> rejected;

  bool get isEmpty => taskIds.isEmpty;
}

/// Aggregated state of a batch, derived from its tasks.
class BatchSummary {
  const BatchSummary({
    required this.batchId,
    required this.label,
    required this.total,
    required this.queued,
    required this.running,
    required this.succeeded,
    required this.failed,
    required this.cancelled,
    required this.progress,
  });

  final String batchId;
  final String? label;
  final int total;
  final int queued;
  final int running;
  final int succeeded;
  final int failed;
  final int cancelled;

  /// 0..1, finished tasks count as complete.
  final double progress;

  bool get isDone => total > 0 && queued == 0 && running == 0;
  bool get hasFailures => failed > 0;
  int get finished => succeeded + failed + cancelled;

  static BatchSummary of(String batchId, String? label, List<ConversionTask> rows) {
    var queued = 0, running = 0, succeeded = 0, failed = 0, cancelled = 0;
    var progress = 0.0;
    for (final t in rows) {
      switch (t.status) {
        case TaskStatus.queued:
          queued++;
        case TaskStatus.running:
          running++;
          progress += t.progress.clamp(0.0, 1.0);
        case TaskStatus.succeeded:
          succeeded++;
          progress += 1;
        case TaskStatus.failed:
          failed++;
          progress += 1;
        case TaskStatus.cancelled:
          cancelled++;
          progress += 1;
      }
    }
    return BatchSummary(
      batchId: batchId,
      label: label,
      total: rows.length,
      queued: queued,
      running: running,
      succeeded: succeeded,
      failed: failed,
      cancelled: cancelled,
      progress: rows.isEmpty ? 0 : progress / rows.length,
    );
  }
}

/// Creates groups of tasks ("convert these files to X") and reports their
/// aggregated progress.
class BatchManager {
  BatchManager({
    required TaskManager tasks,
    required AppDatabase database,
    required String Function(String format) extensionFor,
  })  : _tasks = tasks,
        _db = database,
        _extensionFor = extensionFor;

  final TaskManager _tasks;
  final AppDatabase _db;

  /// Maps a format id/extension to the extension used for output files
  /// (use the format registry of the engine).
  final String Function(String format) _extensionFor;

  /// One conversion task per input file; outputs go to [outputDir] (or the folder
  /// returned by [outputDirFor], e.g. next to the original) and never collide (`photo.png`, `photo (1).png`, ...).
  Future<BatchCreationResult> createBatch({
    required List<String> inputPaths,
    required String targetFormat,
    String? outputDir,
    String Function(String inputPath)? outputDirFor,
    String? label,
    Map<String, String> options = const {},
    PlannerOptions planner = const PlannerOptions(),
    String? sourceFormat,
    bool overwrite = false,
    bool failFast = false,
    int priority = 0,
  }) async {
    if (inputPaths.isEmpty) throw ArgumentError.value(inputPaths, 'inputPaths', 'must not be empty');
    if (outputDir == null && outputDirFor == null) {
      throw ArgumentError('either outputDir or outputDirFor is required');
    }

    final ext = _extensionFor(targetFormat);
    final used = <String>{};
    final specs = <TaskSpec>[];
    for (final input in inputPaths) {
      final dir = outputDirFor?.call(input) ?? outputDir!;
      final output = _uniqueOutput(dir, p.basenameWithoutExtension(input), ext, used, overwrite);
      used.add(output);
      specs.add(TaskSpec(
        inputPath: input,
        outputPath: output,
        targetFormat: targetFormat,
        sourceFormat: sourceFormat,
        options: options,
        planner: planner,
        overwrite: overwrite,
        priority: priority,
      ));
    }
    return createBatchFromSpecs(specs, label: label, failFast: failFast);
  }

  /// Queues one task per spec as a batch. Specs that fail validation are reported
  /// in [BatchCreationResult.rejected] (the rest still run).
  Future<BatchCreationResult> createBatchFromSpecs(
    List<TaskSpec> specs, {
    String? label,
    bool failFast = false,
  }) async {
    if (specs.isEmpty) throw ArgumentError.value(specs, 'specs', 'must not be empty');
    final batchId = newId('b');
    await _db.batchesDao.create(id: batchId, label: label, failFast: failFast);

    final queued = await _tasks.enqueueAll(specs, batchId: batchId);
    final taskIds = queued.ids;
    final rejected = [for (final (spec, e) in queued.rejected) RejectedInput(spec.inputPath, e.code, e.message)];

    if (taskIds.isEmpty) await _db.batchesDao.remove(batchId); // nothing to track
    return BatchCreationResult(batchId: batchId, taskIds: taskIds, rejected: rejected);
  }

  String _uniqueOutput(String dir, String base, String ext, Set<String> used, bool overwrite) {
    String candidate(int n) => p.join(dir, n == 0 ? '$base.$ext' : '$base ($n).$ext');
    var n = 0;
    while (used.contains(candidate(n)) || (!overwrite && File(candidate(n)).existsSync())) {
      n++;
    }
    return candidate(n);
  }

  Future<BatchSummary?> summary(String batchId) async {
    final batch = await _db.batchesDao.find(batchId);
    if (batch == null) return null;
    return BatchSummary.of(batchId, batch.label, await _db.tasksDao.batchTasks(batchId));
  }

  /// Emits a new summary whenever a task of the batch changes.
  Stream<BatchSummary> watchSummary(String batchId) async* {
    final batch = await _db.batchesDao.find(batchId);
    await for (final rows in _db.tasksDao.watchBatchTasks(batchId)) {
      yield BatchSummary.of(batchId, batch?.label, rows);
    }
  }

  Stream<List<ConversionTask>> watchTasks(String batchId) => _db.tasksDao.watchBatchTasks(batchId);

  /// Cancels all unfinished tasks of the batch; returns how many.
  Future<int> cancel(String batchId) => _tasks.cancelBatch(batchId);

  /// Re-queues the failed tasks of the batch; returns how many.
  Future<int> retryFailed(String batchId) => _tasks.retryFailed(batchId);
}
