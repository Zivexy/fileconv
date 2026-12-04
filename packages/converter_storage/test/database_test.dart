// Requires generated code: `dart run build_runner build` in this package.
import 'package:converter_storage/converter_storage.dart';
import 'package:drift/drift.dart' show Value;
import 'package:drift/native.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  late AppDatabase db;

  setUp(() => db = AppDatabase(NativeDatabase.memory()));
  tearDown(() => db.close());

  ConversionTasksCompanion task(String id, TaskStatus status) =>
      ConversionTasksCompanion.insert(
        id: id,
        inputPath: '/in/$id.txt',
        outputPath: '/out/$id.md',
        targetFormat: 'md',
        status: status,
      );

  test('task lifecycle ends up in history', () async {
    final dao = db.tasksDao;
    await dao.enqueue(task('t1', TaskStatus.queued));
    expect(await dao.watchActive().first, hasLength(1));

    await dao.markRunning('t1', sourceFormat: 'txt', planJson: '{}');
    await dao.updateProgress('t1', 0.5);
    await dao.markFinished('t1', status: TaskStatus.succeeded);

    final row = (await dao.findById('t1'))!;
    expect(row.status, TaskStatus.succeeded);
    expect(row.progress, 1.0);
    expect(row.sourceFormat, 'txt');
    expect(row.finishedAt, isNotNull);
    expect(await dao.watchActive().first, isEmpty);
    expect(await dao.watchHistory().first, hasLength(1));
  });

  test('interrupted tasks are failed on startup', () async {
    await db.tasksDao.enqueue(task('t2', TaskStatus.running));
    expect(await db.tasksDao.failInterruptedTasks(), 1);
    final row = (await db.tasksDao.findById('t2'))!;
    expect(row.status, TaskStatus.failed);
    expect(row.errorCode, 'interrupted');
  });

  test('cache honours ttl and file metadata honours mtime', () async {
    await db.cacheDao.putValue('k', 'v');
    expect(await db.cacheDao.getValue('k'), 'v');
    await db.cacheDao.putValue('old', 'v', ttl: const Duration(seconds: -5));
    expect(await db.cacheDao.getValue('old'), isNull);

    final mtime = DateTime.fromMillisecondsSinceEpoch(1700000000000);
    await db.fileMetadataDao.upsert(
      path: '/a.png',
      sizeBytes: 10,
      modifiedAt: mtime,
      detectedFormat: 'png',
    );
    expect(
      await db.fileMetadataDao
          .findFresh(path: '/a.png', sizeBytes: 10, modifiedAt: mtime),
      isNotNull,
    );
    expect(
      await db.fileMetadataDao
          .findFresh(path: '/a.png', sizeBytes: 11, modifiedAt: mtime),
      isNull,
    );
  });

  test('recovery requeues interrupted tasks within attempt budget', () async {
    final dao = db.tasksDao;
    await dao.enqueue(task('a', TaskStatus.running));
    await dao.markRunning('a', attempt: 1);
    await dao.enqueue(task('b', TaskStatus.running));
    await dao.markRunning('b', attempt: 3);

    final report = await dao.recoverInterrupted(maxAttempts: 3);
    expect(report.requeued, 1);
    expect(report.failed, 1);
    expect((await dao.findById('a'))!.status, TaskStatus.queued);
    expect((await dao.findById('b'))!.status, TaskStatus.failed);
  });

  test('queue order, batches and retry reset', () async {
    await db.batchesDao.create(id: 'batch1', label: 'demo', failFast: true);
    await db.tasksDao.enqueue(ConversionTasksCompanion.insert(
      id: 'low',
      inputPath: '/i',
      outputPath: '/o',
      targetFormat: 'md',
      status: TaskStatus.queued,
      batchId: const Value('batch1'),
    ));
    await db.tasksDao.enqueue(ConversionTasksCompanion.insert(
      id: 'high',
      inputPath: '/i',
      outputPath: '/o2',
      targetFormat: 'md',
      status: TaskStatus.queued,
      priority: const Value(5),
      batchId: const Value('batch1'),
    ));
    final queued = await db.tasksDao.queuedTasks();
    expect(queued.map((t) => t.id), ['high', 'low']);
    expect(await db.tasksDao.batchTasks('batch1'), hasLength(2));
    expect((await db.batchesDao.find('batch1'))!.failFast, isTrue);

    await db.tasksDao.markFinished('low',
        status: TaskStatus.failed, errorCode: 'io', errorMessage: 'x');
    await db.tasksDao.resetForRetry('low');
    final row = (await db.tasksDao.findById('low'))!;
    expect(row.status, TaskStatus.queued);
    expect(row.errorCode, isNull);
    expect(row.attempt, 0);
  });
}
