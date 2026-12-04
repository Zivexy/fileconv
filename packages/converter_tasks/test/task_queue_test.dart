import 'package:converter_tasks/converter_tasks.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('priority first, FIFO within a priority', () async {
    final q = PriorityTaskQueue<String>()
      ..add('a')
      ..add('b', priority: 5)
      ..add('c')
      ..add('d', priority: 5);
    final order = [for (var i = 0; i < 4; i++) await q.take()];
    expect(order, ['b', 'd', 'a', 'c']);
  });

  test('take waits for items; remove and close behave', () async {
    final q = PriorityTaskQueue<String>();
    final pending = q.take();
    q.add('x');
    expect(await pending, 'x');

    q.add('y');
    expect(q.remove('y'), isTrue);
    expect(q.remove('y'), isFalse);

    final waiting = q.take();
    q.close();
    expect(await waiting, isNull);
    q.add('ignored');
    expect(q.length, 0);
  });

  test('worker pool limits concurrency and can pause', () async {
    final q = PriorityTaskQueue<int>();
    var running = 0, maxRunning = 0;
    final done = <int>[];
    final pool = WorkerPool<int>(
      concurrency: 2,
      queue: q,
      handler: (i) async {
        running++;
        maxRunning = running > maxRunning ? running : maxRunning;
        await Future<void>.delayed(const Duration(milliseconds: 20));
        running--;
        done.add(i);
      },
    )..start();

    for (var i = 0; i < 6; i++) {
      q.add(i);
    }
    await Future<void>.delayed(const Duration(milliseconds: 200));
    expect(done, hasLength(6));
    expect(maxRunning, 2);

    pool.pause();
    q.add(99);
    await Future<void>.delayed(const Duration(milliseconds: 60));
    expect(done.contains(99), isFalse);
    pool.resume();
    await Future<void>.delayed(const Duration(milliseconds: 60));
    expect(done.contains(99), isTrue);
    await pool.stop();
  });
}
