import 'package:drift/drift.dart';

enum TaskStatus { queued, running, succeeded, failed, cancelled }

extension TaskStatusX on TaskStatus {
  bool get isActive => this == TaskStatus.queued || this == TaskStatus.running;
  bool get isFinished => !isActive;
}

/// One conversion job. Finished rows double as the conversion history.
@TableIndex(name: 'conversion_tasks_status', columns: {#status})
@TableIndex(name: 'conversion_tasks_created', columns: {#createdAt})
@TableIndex(name: 'conversion_tasks_batch', columns: {#batchId})
class ConversionTasks extends Table {
  /// Same id that is passed to the Rust core as the request id.
  TextColumn get id => text()();
  TextColumn get inputPath => text()();
  TextColumn get outputPath => text()();
  TextColumn get sourceFormat => text().nullable()();
  TextColumn get targetFormat => text()();
  IntColumn get status => intEnum<TaskStatus>()();
  RealColumn get progress => real().withDefault(const Constant(0.0))();
  TextColumn get optionsJson => text().withDefault(const Constant('{}'))();

  /// Serialized `ConversionPlan` (routing decided by the planner).
  TextColumn get planJson => text().nullable()();
  TextColumn get errorCode => text().nullable()();
  TextColumn get errorMessage => text().nullable()();
  DateTimeColumn get createdAt => dateTime().withDefault(currentDateAndTime)();
  DateTimeColumn get startedAt => dateTime().nullable()();
  DateTimeColumn get finishedAt => dateTime().nullable()();

  /// Groups tasks created together (see `ConversionBatches`).
  TextColumn get batchId => text().nullable()();

  /// Number of attempts started so far (for retry / error recovery).
  IntColumn get attempt => integer().withDefault(const Constant(0))();

  /// Higher runs first.
  IntColumn get priority => integer().withDefault(const Constant(0))();

  /// When a task waiting for a retry becomes runnable again.
  DateTimeColumn get nextRetryAt => dateTime().nullable()();

  @override
  Set<Column> get primaryKey => {id};
}
