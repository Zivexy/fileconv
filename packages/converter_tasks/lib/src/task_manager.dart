import 'dart:async';

import 'package:converter_bridge/converter_bridge.dart';
import 'package:converter_storage/converter_storage.dart';
import 'package:drift/drift.dart' show Value;
import 'package:logging/logging.dart';

import 'gateway.dart';
import 'ids.dart';
import 'task_queue.dart';
import 'task_spec.dart';
import 'validator.dart';
import 'worker_pool.dart';

/// Live events (in addition to the persisted state in the database).
sealed class TaskEvent {
  const TaskEvent(this.taskId);
  final String taskId;
}

class TaskEnqueued extends TaskEvent {
  const TaskEnqueued(super.taskId);
}

class TaskStarted extends TaskEvent {
  const TaskStarted(super.taskId, this.attempt);
  final int attempt;
}

class TaskProgressed extends TaskEvent {
  const TaskProgressed(super.taskId, this.fraction, this.message);
  final double fraction;
  final String? message;
}

/// An attempt failed; the task goes back to the queue after [delay].
class TaskRetrying extends TaskEvent {
  const TaskRetrying(super.taskId, this.attempt, this.delay, this.reason);
  final int attempt;
  final Duration delay;
  final String reason;
}

class TaskFinished extends TaskEvent {
  const TaskFinished(super.taskId, this.status, {this.errorCode, this.errorMessage});
  final TaskStatus status;
  final String? errorCode;
  final String? errorMessage;
}

/// Outcome of [TaskManager.enqueueAll].
class EnqueueResult {
  const EnqueueResult(this.ids, this.rejected);

  /// Ids of the queued tasks, in input order.
  final List<String> ids;
  final List<(TaskSpec, TaskValidationException)> rejected;
}

class _RunState {
  DateTime lastWrite = DateTime.fromMillisecondsSinceEpoch(0);
  double lastFraction = -1;
}

/// Task queue + worker pool + persistence + progress + cancellation + retries.
///
/// State lives in the database (`ConversionTasks`), so the UI can simply watch
/// it; [events] adds smooth in-memory progress on top.
class TaskManager {
  TaskManager({
    required AppDatabase database,
    required ConversionGateway gateway,
    this.maxConcurrent = 2,
    this.retryPolicy = const RetryPolicy(),
    this.validator = const TaskValidator(),
    Logger? logger,
  })  : _db = database,
        _gateway = gateway,
        _log = logger ?? Logger('TaskManager') {
    _pool = WorkerPool<String>(
      concurrency: maxConcurrent,
      queue: _queue,
      handler: _runTask,
      onError: (e, st, id) => _log.severe('Worker crashed on task $id', e, st),
    );
  }

  final AppDatabase _db;
  final ConversionGateway _gateway;
  final Logger _log;
  final int maxConcurrent;
  final RetryPolicy retryPolicy;
  final TaskValidator validator;

  final PriorityTaskQueue<String> _queue = PriorityTaskQueue<String>();
  late final WorkerPool<String> _pool;
  final Map<String, Timer> _retryTimers = {};
  final Map<String, Timer> _cancelPollers = {};
  final Set<String> _cancelRequested = {};
  final Map<String, _RunState> _running = {};
  final StreamController<TaskEvent> _events = StreamController<TaskEvent>.broadcast();
  bool _started = false;
  bool _shuttingDown = false;

  TasksDao get _tasks => _db.tasksDao;

  Stream<TaskEvent> get events => _events.stream;
  int get runningCount => _running.length;
  int get queuedCount => _queue.length + _retryTimers.length;
  bool get isPaused => _pool.isPaused;

  // ------------------------------------------------------------------ lifecycle

  /// Recovers interrupted tasks, loads the persisted queue and starts the workers.
  Future<void> start() async {
    if (_started) return;
    _started = true;
    final report = await _tasks.recoverInterrupted(maxAttempts: retryPolicy.maxAttempts);
    if (report.requeued > 0 || report.failed > 0) {
      _log.warning('Recovery: ${report.requeued} task(s) requeued, ${report.failed} failed');
    }
    for (final row in await _tasks.queuedTasks()) {
      if (_queue.contains(row.id) || _retryTimers.containsKey(row.id)) continue;
      _schedule(row.id, row.priority, row.nextRetryAt);
    }
    _pool.start();
    _log.info('Task manager started (concurrency $maxConcurrent)');
  }

  /// Cancels running conversions (they are requeued for the next start), waits for
  /// the workers and closes the event stream.
  Future<void> dispose() async {
    if (_shuttingDown) return;
    _shuttingDown = true;
    for (final t in _retryTimers.values) {
      t.cancel();
    }
    _retryTimers.clear();
    for (final id in _running.keys.toList()) {
      _cancelRequested.add(id);
      _gateway.cancel(id);
    }
    await _pool.stop();
    for (final t in _cancelPollers.values) {
      t.cancel();
    }
    _cancelPollers.clear();
    await _events.close();
  }

  void pause() => _pool.pause();
  void resume() => _pool.resume();

  // -------------------------------------------------------------------- enqueue

  /// Validates and queues a task. Throws [TaskValidationException] for bad input.
  Future<String> enqueue(TaskSpec spec, {String? batchId, String? id}) async {
    await validator.validate(spec);
    final taskId = id ?? newId();
    await _insert(taskId, spec, batchId);
    _makeRunnable(taskId, spec);
    return taskId;
  }

  /// Validates and stores all [specs] first and only then makes them runnable, so a
  /// batch starts as a unit (and fail-fast always sees every task of the batch).
  /// Specs that fail validation are returned in [EnqueueResult.rejected].
  Future<EnqueueResult> enqueueAll(List<TaskSpec> specs, {String? batchId}) async {
    final accepted = <(String, TaskSpec)>[];
    final rejected = <(TaskSpec, TaskValidationException)>[];
    for (final spec in specs) {
      try {
        await validator.validate(spec);
      } on TaskValidationException catch (e) {
        rejected.add((spec, e));
        continue;
      }
      final id = newId();
      await _insert(id, spec, batchId);
      accepted.add((id, spec));
    }
    // no awaits from here on: every accepted task enters the queue before any worker continues
    for (final (id, spec) in accepted) {
      _makeRunnable(id, spec);
    }
    return EnqueueResult([for (final (id, _) in accepted) id], rejected);
  }

  Future<void> _insert(String id, TaskSpec spec, String? batchId) =>
      _tasks.enqueue(ConversionTasksCompanion.insert(
        id: id,
        inputPath: spec.inputPath,
        outputPath: spec.outputPath,
        targetFormat: spec.targetFormat,
        status: TaskStatus.queued,
        sourceFormat: Value(spec.sourceFormat),
        optionsJson: Value(spec.optionsJson),
        priority: Value(spec.priority),
        batchId: Value(batchId),
      ));

  void _makeRunnable(String id, TaskSpec spec) {
    _emit(TaskEnqueued(id));
    _queue.add(id, priority: spec.priority);
  }

  void _schedule(String id, int priority, DateTime? notBefore) {
    final delay = notBefore?.difference(DateTime.now());
    if (delay != null && delay > Duration.zero) {
      _retryTimers[id]?.cancel();
      _retryTimers[id] = Timer(delay, () {
        _retryTimers.remove(id);
        _queue.add(id, priority: priority);
      });
    } else {
      _queue.add(id, priority: priority);
    }
  }

  // --------------------------------------------------------------------- queries

  Stream<List<ConversionTask>> watchActive() => _tasks.watchActive();
  Stream<List<ConversionTask>> watchHistory({int limit = 200}) => _tasks.watchHistory(limit: limit);
  Stream<List<ConversionTask>> watchAll({int limit = 500}) => _tasks.watchAll(limit: limit);
  Future<ConversionTask?> find(String id) => _tasks.findById(id);

  // ------------------------------------------------------------------ cancelling

  /// Cancels a queued, waiting-for-retry or running task. Returns `false` if the
  /// task does not exist or is already finished.
  Future<bool> cancel(String id) async {
    final row = await _tasks.findById(id);
    if (row == null || row.status.isFinished) return false;

    final wasQueued = _queue.remove(id);
    final waitingTimer = _retryTimers.remove(id);
    waitingTimer?.cancel();
    if (wasQueued || waitingTimer != null) {
      await _finish(id, TaskStatus.cancelled);
      return true;
    }

    // Running (or just picked up by a worker): signal the core and keep trying
    // for a moment, because the Rust side registers its cancel token slightly
    // after the conversion starts.
    _cancelRequested.add(id);
    if (!_gateway.cancel(id)) _startCancelPoller(id);
    return true;
  }

  Future<int> cancelBatch(String batchId) async {
    var n = 0;
    for (final t in await _tasks.batchTasks(batchId)) {
      if (t.status.isActive && await cancel(t.id)) n++;
    }
    return n;
  }

  void _startCancelPoller(String id) {
    _cancelPollers[id]?.cancel();
    var tries = 0;
    _cancelPollers[id] = Timer.periodic(const Duration(milliseconds: 100), (timer) {
      tries++;
      final done = !_cancelRequested.contains(id) || _gateway.cancel(id) || tries >= 50;
      if (done) {
        timer.cancel();
        _cancelPollers.remove(id);
      }
    });
  }

  // --------------------------------------------------------------------- retrying

  /// Manual retry of a failed or cancelled task (fresh attempt counter).
  Future<bool> retry(String id) async {
    final row = await _tasks.findById(id);
    if (row == null || row.status.isActive || row.status == TaskStatus.succeeded) return false;
    await _tasks.resetForRetry(id);
    _emit(TaskEnqueued(id));
    _queue.add(id, priority: row.priority);
    return true;
  }

  Future<int> retryFailed(String batchId) async {
    var n = 0;
    for (final t in await _tasks.batchTasks(batchId)) {
      if (t.status == TaskStatus.failed && await retry(t.id)) n++;
    }
    return n;
  }

  Future<void> remove(String id) async {
    await cancel(id);
    await _tasks.deleteTask(id);
  }

  Future<int> clearHistory() => _tasks.clearHistory();

  // ---------------------------------------------------------------------- worker

  Future<void> _runTask(String id) async {
    final row = await _tasks.findById(id);
    if (row == null || row.status != TaskStatus.queued) {
      _cancelRequested.remove(id);
      return;
    }
    if (_cancelRequested.remove(id)) {
      await _finish(id, TaskStatus.cancelled);
      return;
    }

    final spec = TaskSpec.fromRow(row);
    final attempt = row.attempt + 1;
    await _tasks.markRunning(id, attempt: attempt);
    final state = _running[id] = _RunState();
    _emit(TaskStarted(id, attempt));
    _log.fine('Task $id started (attempt $attempt)');

    ConversionResult? result;
    Object? error;
    try {
      result = await _execute(id, spec, state);
    } catch (e, st) {
      error = e;
      _log.warning('Task $id threw', e, st);
    } finally {
      _running.remove(id);
      _cancelPollers.remove(id)?.cancel();
    }
    final cancelRequested = _cancelRequested.remove(id);
    await _complete(row, spec, attempt, result, error, cancelRequested);
  }

  Future<ConversionResult> _execute(String id, TaskSpec spec, _RunState state) async {
    ConversionResult? result;
    await for (final event in _gateway.convert(spec.toRequest(id))) {
      switch (event) {
        case ConversionProgress(:final fraction, :final message):
          _onProgress(id, state, fraction, message);
        case ConversionCompleted(result: final r):
          result = r;
      }
    }
    if (result == null) {
      throw const ConverterException('internal', 'conversion stream ended without a result');
    }
    return result;
  }

  void _onProgress(String id, _RunState state, double fraction, String? message) {
    _emit(TaskProgressed(id, fraction, message));
    final now = DateTime.now();
    final due = now.difference(state.lastWrite) >= const Duration(milliseconds: 250) &&
        (fraction - state.lastFraction).abs() >= 0.005;
    if (due && !_shuttingDown) {
      state.lastWrite = now;
      state.lastFraction = fraction;
      unawaited(_tasks.updateProgress(id, fraction).catchError((Object e) {
        _log.fine('progress write failed: $e');
      }));
    }
  }

  Future<void> _complete(
    ConversionTask row,
    TaskSpec spec,
    int attempt,
    ConversionResult? result,
    Object? error,
    bool cancelRequested,
  ) async {
    final id = row.id;
    if (result != null && result.isSuccess) {
      await _finish(id, TaskStatus.succeeded,
          sourceFormat: result.sourceFormat, planJson: result.plan?.json);
      return;
    }
    final cancelled = result?.status == ConversionStatus.cancelled || cancelRequested;
    if (cancelled) {
      if (_shuttingDown) {
        // Interrupted by app shutdown: run again on the next start.
        await _tasks.resetForRetry(id);
      } else {
        await _finish(id, TaskStatus.cancelled);
      }
      return;
    }

    final code = result?.errorCode ?? (error is ConverterException ? error.code : 'internal');
    final message = result?.errorMessage ?? error?.toString() ?? 'Unknown error';

    if (attempt < retryPolicy.maxAttempts && retryPolicy.isRetryable(code)) {
      var next = spec;
      if (retryPolicy.tryAlternativeEngine && code == 'engine_failed' && result != null) {
        next = await _specAvoidingFailedEngine(spec, result) ?? spec;
      }
      final delay = retryPolicy.delayFor(attempt);
      await _tasks.requeueForRetry(
        id,
        errorCode: code,
        errorMessage: message,
        nextRetryAt: DateTime.now().add(delay),
        optionsJson: next.optionsJson,
      );
      _emit(TaskRetrying(id, attempt, delay, message));
      _log.info('Task $id failed ($code), retry ${attempt + 1}/${retryPolicy.maxAttempts} in ${delay.inMilliseconds} ms');
      _retryTimers[id] = Timer(delay, () {
        _retryTimers.remove(id);
        _queue.add(id, priority: row.priority);
      });
      return;
    }

    await _finish(id, TaskStatus.failed,
        errorCode: code,
        errorMessage: message,
        sourceFormat: result?.sourceFormat,
        planJson: result?.plan?.json);
    final batchId = row.batchId;
    if (batchId != null) await _applyFailFast(batchId);
  }

  /// Excludes the engine that just failed, if the planner still finds another route.
  Future<TaskSpec?> _specAvoidingFailedEngine(TaskSpec spec, ConversionResult result) async {
    final engine = result.errorEngineId;
    final source = result.sourceFormat ?? spec.sourceFormat;
    if (engine == null || source == null) return null;
    if (spec.options.containsKey('operation')) return null; // operations have no alternative route
    if (spec.planner.excludedEngines.contains(engine)) return null;
    final planner = spec.planner.copyWith(excludedEngines: [...spec.planner.excludedEngines, engine]);
    try {
      await _gateway.plan(source, spec.targetFormat, options: planner);
      _log.info('Next attempt avoids engine "$engine"');
      return spec.copyWith(planner: planner);
    } catch (_) {
      return null;
    }
  }

  Future<void> _applyFailFast(String batchId) async {
    final batch = await _db.batchesDao.find(batchId);
    if (batch != null && batch.failFast) {
      final n = await cancelBatch(batchId);
      if (n > 0) _log.info('Batch $batchId: fail-fast cancelled $n task(s)');
    }
  }

  Future<void> _finish(
    String id,
    TaskStatus status, {
    String? errorCode,
    String? errorMessage,
    String? sourceFormat,
    String? planJson,
  }) async {
    await _tasks.markFinished(
      id,
      status: status,
      errorCode: errorCode,
      errorMessage: errorMessage,
      sourceFormat: sourceFormat,
      planJson: planJson,
    );
    _emit(TaskFinished(id, status, errorCode: errorCode, errorMessage: errorMessage));
  }

  void _emit(TaskEvent event) {
    if (!_events.isClosed) _events.add(event);
  }
}
