import 'dart:io';

import 'package:converter_storage/converter_storage.dart';
import 'package:converter_tasks/converter_tasks.dart';
import 'package:drift/native.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:path/path.dart' as p;

import 'fake_gateway.dart';

const _fastRetry = RetryPolicy(
  maxAttempts: 3,
  baseDelay: Duration(milliseconds: 10),
  maxDelay: Duration(milliseconds: 20),
);

Future<void> waitUntil(Future<bool> Function() cond, {int ms = 3000}) async {
  final deadline = DateTime.now().add(Duration(milliseconds: ms));
  while (!await cond()) {
    if (DateTime.now().isAfter(deadline)) fail('condition not met within $ms ms');
    await Future<void>.delayed(const Duration(milliseconds: 10));
  }
}

void main() {
  late AppDatabase db;
  late Directory tmp;
  var counter = 0;

  setUp(() {
    db = AppDatabase(NativeDatabase.memory());
    tmp = Directory.systemTemp.createTempSync('tasks_test');
  });

  tearDown(() async {
    await db.close();
    tmp.deleteSync(recursive: true);
  });

  TaskSpec spec({int priority = 0, Map<String, String> options = const {}}) {
    final n = counter++;
    final input = File(p.join(tmp.path, 'in$n.txt'))..writeAsStringSync('hello');
    return TaskSpec(
      inputPath: input.path,
      outputPath: p.join(tmp.path, 'out$n.md'),
      targetFormat: 'md',
      priority: priority,
      options: options,
    );
  }

  Future<TaskStatus> statusOf(TaskManager m, String id) async => (await m.find(id))!.status;

  TaskManager manager(FakeGateway g, {int concurrency = 2, RetryPolicy retry = _fastRetry}) =>
      TaskManager(database: db, gateway: g, maxConcurrent: concurrency, retryPolicy: retry);

  test('runs tasks with limited concurrency and reports success', () async {
    final g = FakeGateway((r, call, cancelled, progress) async {
      progress(0.5);
      await Future<void>.delayed(const Duration(milliseconds: 40));
      return okResult(r);
    });
    final m = manager(g);
    await m.start();
    final ids = [for (var i = 0; i < 5; i++) await m.enqueue(spec())];

    await waitUntil(() async {
      for (final id in ids) {
        if (await statusOf(m, id) != TaskStatus.succeeded) return false;
      }
      return true;
    });
    expect(g.maxRunning, 2);
    expect((await m.find(ids.first))!.progress, 1.0);
    await m.dispose();
  });

  test('retries retryable errors with backoff, then succeeds', () async {
    final g = FakeGateway((r, call, cancelled, progress) async =>
        call < 2 ? failResult(r, 'io') : okResult(r));
    final m = manager(g);
    final retries = <TaskRetrying>[];
    m.events.where((e) => e is TaskRetrying).cast<TaskRetrying>().listen(retries.add);
    await m.start();
    final id = await m.enqueue(spec());

    await waitUntil(() async => await statusOf(m, id) == TaskStatus.succeeded);
    expect(g.calls[id], 2);
    expect((await m.find(id))!.attempt, 2);
    expect(retries, hasLength(1));
    await m.dispose();
  });

  test('non-retryable errors fail at once; retryable ones stop at maxAttempts', () async {
    final g = FakeGateway((r, call, cancelled, progress) async =>
        r.inputPath.endsWith('in0.txt') ? failResult(r, 'no_route') : failResult(r, 'io'));
    counter = 0;
    final m = manager(g);
    await m.start();
    final hard = await m.enqueue(spec());
    final soft = await m.enqueue(spec());

    await waitUntil(() async =>
        await statusOf(m, hard) == TaskStatus.failed && await statusOf(m, soft) == TaskStatus.failed);
    expect(g.calls[hard], 1);
    expect((await m.find(hard))!.errorCode, 'no_route');
    expect(g.calls[soft], 3);
    expect((await m.find(soft))!.errorCode, 'io');
    await m.dispose();
  });

  test('a failed engine is excluded from the next attempt when a route remains', () async {
    final g = FakeGateway((r, call, cancelled, progress) async =>
        call == 1 ? failResult(r, 'engine_failed', engine: 'ffmpeg') : okResult(r));
    final m = manager(g);
    await m.start();
    final id = await m.enqueue(spec());

    await waitUntil(() async => await statusOf(m, id) == TaskStatus.succeeded);
    expect(g.plannedWith.single.excludedEngines, ['ffmpeg']);
    final stored = TaskSpec.fromRow((await m.find(id))!);
    expect(stored.planner.excludedEngines, ['ffmpeg']);
    await m.dispose();
  });

  test('cancel works for queued and running tasks', () async {
    final g = FakeGateway((r, call, cancelled, progress) async {
      await Future.any([cancelled, Future<void>.delayed(const Duration(seconds: 5))]);
      return cancelledResult(r);
    });
    final m = manager(g, concurrency: 1);
    await m.start();
    final first = await m.enqueue(spec());
    final second = await m.enqueue(spec());

    await waitUntil(() async => await statusOf(m, first) == TaskStatus.running);
    expect(await m.cancel(second), isTrue);
    expect(await statusOf(m, second), TaskStatus.cancelled);
    expect(g.calls.containsKey(second), isFalse);

    expect(await m.cancel(first), isTrue);
    await waitUntil(() async => await statusOf(m, first) == TaskStatus.cancelled);
    expect(await m.cancel(first), isFalse); // already finished
    await m.dispose();
  });

  test('queued tasks survive a restart; interrupted ones are recovered', () async {
    final g1 = FakeGateway((r, call, cancelled, progress) async {
      await Future.any([cancelled, Future<void>.delayed(const Duration(seconds: 5))]);
      return cancelledResult(r);
    });
    final m1 = manager(g1, concurrency: 1);
    await m1.start();
    final running = await m1.enqueue(spec());
    final waiting = await m1.enqueue(spec());
    await waitUntil(() async => await statusOf(m1, running) == TaskStatus.running);
    await m1.dispose(); // simulates app shutdown

    expect(await statusOf(m1, running), TaskStatus.queued);
    expect(await statusOf(m1, waiting), TaskStatus.queued);

    final g2 = FakeGateway((r, call, cancelled, progress) async => okResult(r));
    final m2 = manager(g2);
    await m2.start();
    await waitUntil(() async =>
        await statusOf(m2, running) == TaskStatus.succeeded &&
        await statusOf(m2, waiting) == TaskStatus.succeeded);
    await m2.dispose();
  });

  test('higher priority runs first; validation rejects bad input', () async {
    final order = <String>[];
    final g = FakeGateway((r, call, cancelled, progress) async {
      order.add(r.id);
      return okResult(r);
    });
    final m = manager(g, concurrency: 1);
    final low = await m.enqueue(spec());
    final high = await m.enqueue(spec(priority: 9));
    await m.start();
    await waitUntil(() async => order.length == 2);
    expect(order, [high, low]);

    expect(
      () => m.enqueue(TaskSpec(
          inputPath: p.join(tmp.path, 'missing.txt'), outputPath: p.join(tmp.path, 'x.md'), targetFormat: 'md')),
      throwsA(isA<TaskValidationException>()),
    );
    await m.dispose();
  });

  test('manual retry re-runs a failed task', () async {
    final g = FakeGateway((r, call, cancelled, progress) async =>
        call == 1 ? failResult(r, 'no_route') : okResult(r));
    final m = manager(g);
    await m.start();
    final id = await m.enqueue(spec());
    await waitUntil(() async => await statusOf(m, id) == TaskStatus.failed);

    expect(await m.retry(id), isTrue);
    await waitUntil(() async => await statusOf(m, id) == TaskStatus.succeeded);
    await m.dispose();
  });

  test('batch: unique outputs, rejected inputs, summary, fail-fast', () async {
    final g = FakeGateway((r, call, cancelled, progress) async =>
        r.inputPath.contains('bad') ? failResult(r, 'no_route') : okResult(r));
    final m = manager(g, concurrency: 1);
    final batches = BatchManager(tasks: m, database: db, extensionFor: (f) => f);
    await m.start();

    final dirA = Directory(p.join(tmp.path, 'a'))..createSync();
    final dirB = Directory(p.join(tmp.path, 'b'))..createSync();
    File(p.join(dirA.path, 'photo.txt')).writeAsStringSync('1');
    File(p.join(dirB.path, 'photo.txt')).writeAsStringSync('2');

    final result = await batches.createBatch(
      inputPaths: [
        p.join(dirA.path, 'photo.txt'),
        p.join(dirB.path, 'photo.txt'),
        p.join(tmp.path, 'nope.txt'),
      ],
      targetFormat: 'md',
      outputDir: p.join(tmp.path, 'out'),
      label: 'demo',
    );
    expect(result.taskIds, hasLength(2));
    expect(result.rejected.single.code, 'input_missing');
    final outs = [for (final id in result.taskIds) (await m.find(id))!.outputPath];
    expect(outs.map(p.basename).toSet(), {'photo.md', 'photo (1).md'});

    await waitUntil(() async => (await batches.summary(result.batchId))!.isDone);
    final summary = (await batches.summary(result.batchId))!;
    expect(summary.succeeded, 2);
    expect(summary.progress, 1.0);

    // fail-fast: the first task fails for good, the second is cancelled
    final bad = File(p.join(tmp.path, 'bad.txt'))..writeAsStringSync('x');
    final good = File(p.join(tmp.path, 'good.txt'))..writeAsStringSync('x');
    final ff = await batches.createBatch(
      inputPaths: [bad.path, good.path],
      targetFormat: 'md',
      outputDir: p.join(tmp.path, 'out2'),
      failFast: true,
    );
    await waitUntil(() async => (await batches.summary(ff.batchId))!.isDone);
    final s = (await batches.summary(ff.batchId))!;
    expect(s.failed, 1);
    expect(s.cancelled, 1);
    expect(await batches.retryFailed(ff.batchId), 1);
    await m.dispose();
  });
}
