import 'package:drift/drift.dart';

import '../database.dart';
import '../tables/conversion_tasks.dart';

part 'tasks_dao.g.dart';

const _activeStatuses = [TaskStatus.queued, TaskStatus.running];
const _finishedStatuses = [
  TaskStatus.succeeded,
  TaskStatus.failed,
  TaskStatus.cancelled,
];

class RecoveryReport {
  const RecoveryReport({required this.requeued, required this.failed});
  final int requeued;
  final int failed;
}

@DriftAccessor(tables: [ConversionTasks])
class TasksDao extends DatabaseAccessor<AppDatabase> with _$TasksDaoMixin {
  TasksDao(super.attachedDatabase);

  Future<void> enqueue(ConversionTasksCompanion task) =>
      into(conversionTasks).insert(task);

  Future<ConversionTask?> findById(String id) =>
      (select(conversionTasks)..where((t) => t.id.equals(id)))
          .getSingleOrNull();

  Stream<ConversionTask> watchById(String id) =>
      (select(conversionTasks)..where((t) => t.id.equals(id))).watchSingle();

  /// Queued and running tasks, oldest first.
  Stream<List<ConversionTask>> watchActive() => (select(conversionTasks)
        ..where((t) => t.status.isInValues(_activeStatuses))
        ..orderBy([(t) => OrderingTerm.asc(t.createdAt)]))
      .watch();

  /// Finished tasks, newest first.
  Stream<List<ConversionTask>> watchHistory({int limit = 200}) =>
      (select(conversionTasks)
            ..where((t) => t.status.isInValues(_finishedStatuses))
            ..orderBy([(t) => OrderingTerm.desc(t.createdAt)])
            ..limit(limit))
          .watch();

  Future<void> markRunning(
    String id, {
    String? sourceFormat,
    String? planJson,
    int? attempt,
  }) =>
      _update(
        id,
        ConversionTasksCompanion(
          status: const Value(TaskStatus.running),
          startedAt: Value(DateTime.now()),
          attempt: Value.absentIfNull(attempt),
          nextRetryAt: const Value(null),
          sourceFormat: Value.absentIfNull(sourceFormat),
          planJson: Value.absentIfNull(planJson),
        ),
      );

  Future<void> updateProgress(String id, double progress) => _update(
        id,
        ConversionTasksCompanion(progress: Value(progress.clamp(0.0, 1.0))),
      );

  Future<void> markFinished(
    String id, {
    required TaskStatus status,
    String? errorCode,
    String? errorMessage,
    String? sourceFormat,
    String? planJson,
  }) {
    assert(status.isFinished, 'markFinished needs a terminal status');
    return _update(
      id,
      ConversionTasksCompanion(
        status: Value(status),
        finishedAt: Value(DateTime.now()),
        progress: status == TaskStatus.succeeded
            ? const Value(1.0)
            : const Value.absent(),
        errorCode: Value.absentIfNull(errorCode),
        errorMessage: Value.absentIfNull(errorMessage),
        sourceFormat: Value.absentIfNull(sourceFormat),
        planJson: Value.absentIfNull(planJson),
      ),
    );
  }

  /// Call on startup: tasks left queued/running by a crash can never finish.
  Future<int> failInterruptedTasks() =>
      (update(conversionTasks)
            ..where((t) => t.status.isInValues(_activeStatuses)))
          .write(
        ConversionTasksCompanion(
          status: const Value(TaskStatus.failed),
          errorCode: const Value('interrupted'),
          errorMessage: const Value('Application stopped during conversion'),
          finishedAt: Value(DateTime.now()),
        ),
      );

  /// Queued tasks in execution order (priority desc, then oldest first).
  Future<List<ConversionTask>> queuedTasks() => (select(conversionTasks)
        ..where((t) => t.status.equalsValue(TaskStatus.queued))
        ..orderBy([
          (t) => OrderingTerm.desc(t.priority),
          (t) => OrderingTerm.asc(t.createdAt),
        ]))
      .get();

  Stream<List<ConversionTask>> watchAll({int limit = 500}) =>
      (select(conversionTasks)
            ..orderBy([(t) => OrderingTerm.desc(t.createdAt)])
            ..limit(limit))
          .watch();

  Future<List<ConversionTask>> batchTasks(String batchId) =>
      (select(conversionTasks)
            ..where((t) => t.batchId.equals(batchId))
            ..orderBy([(t) => OrderingTerm.asc(t.createdAt)]))
          .get();

  Stream<List<ConversionTask>> watchBatchTasks(String batchId) =>
      (select(conversionTasks)
            ..where((t) => t.batchId.equals(batchId))
            ..orderBy([(t) => OrderingTerm.asc(t.createdAt)]))
          .watch();

  /// A failed attempt that will be retried: back to `queued` with a delay.
  Future<void> requeueForRetry(
    String id, {
    required String errorCode,
    required String errorMessage,
    required DateTime nextRetryAt,
    String? optionsJson,
  }) =>
      _update(
        id,
        ConversionTasksCompanion(
          status: const Value(TaskStatus.queued),
          progress: const Value(0.0),
          errorCode: Value(errorCode),
          errorMessage: Value(errorMessage),
          nextRetryAt: Value(nextRetryAt),
          optionsJson: Value.absentIfNull(optionsJson),
        ),
      );

  /// Manual retry of a finished task: fresh start with a clean state.
  Future<void> resetForRetry(String id) => _update(
        id,
        const ConversionTasksCompanion(
          status: Value(TaskStatus.queued),
          progress: Value(0.0),
          attempt: Value(0),
          errorCode: Value(null),
          errorMessage: Value(null),
          startedAt: Value(null),
          finishedAt: Value(null),
          nextRetryAt: Value(null),
        ),
      );

  /// Startup recovery: tasks that were `running` when the app stopped go back to
  /// the queue (or fail if they already used all attempts). Queued tasks stay.
  Future<RecoveryReport> recoverInterrupted({required int maxAttempts}) =>
      transaction(() async {
        final running = await (select(conversionTasks)
              ..where((t) => t.status.equalsValue(TaskStatus.running)))
            .get();
        var requeued = 0;
        var failed = 0;
        for (final t in running) {
          if (t.attempt >= maxAttempts) {
            failed++;
            await markFinished(
              t.id,
              status: TaskStatus.failed,
              errorCode: 'interrupted',
              errorMessage: 'Application stopped during conversion',
            );
          } else {
            requeued++;
            await _update(
              t.id,
              const ConversionTasksCompanion(
                status: Value(TaskStatus.queued),
                progress: Value(0.0),
              ),
            );
          }
        }
        return RecoveryReport(requeued: requeued, failed: failed);
      });

  /// Attaches a note to a (usually succeeded) task, e.g. `no_gain`.
  Future<void> annotate(String id, {required String code, required String message}) =>
      _update(id, ConversionTasksCompanion(errorCode: Value(code), errorMessage: Value(message)));

  Future<int> deleteTask(String id) =>
      (delete(conversionTasks)..where((t) => t.id.equals(id))).go();

  Future<int> clearHistory() => (delete(conversionTasks)
        ..where((t) => t.status.isInValues(_finishedStatuses)))
      .go();

  Future<int> deleteFinishedBefore(DateTime cutoff) =>
      (delete(conversionTasks)
            ..where((t) =>
                t.status.isInValues(_finishedStatuses) &
                t.createdAt.isSmallerThanValue(cutoff)))
          .go();

  Future<void> _update(String id, ConversionTasksCompanion changes) =>
      (update(conversionTasks)..where((t) => t.id.equals(id))).write(changes);
}
