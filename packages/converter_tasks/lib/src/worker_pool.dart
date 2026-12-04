import 'dart:async';

import 'task_queue.dart';

typedef TaskHandler<T> = Future<void> Function(T item);

/// Runs up to [concurrency] handlers at the same time, pulling from [queue].
///
/// Dart is single-threaded, so "workers" are async loops; the heavy lifting
/// happens in the Rust core on its own thread pool, and this class only limits
/// how many conversions are in flight.
class WorkerPool<T extends Object> {
  WorkerPool({
    required this.concurrency,
    required this.queue,
    required this.handler,
    this.onError,
  }) : assert(concurrency > 0, 'concurrency must be positive');

  final int concurrency;
  final PriorityTaskQueue<T> queue;
  final TaskHandler<T> handler;
  final void Function(Object error, StackTrace stack, T item)? onError;

  final List<Future<void>> _loops = [];
  Completer<void>? _gate;
  bool _started = false;
  int _active = 0;

  int get activeCount => _active;
  bool get isPaused => _gate != null;

  void start() {
    if (_started) return;
    _started = true;
    for (var i = 0; i < concurrency; i++) {
      _loops.add(_loop());
    }
  }

  /// Workers finish their current item, then wait.
  void pause() => _gate ??= Completer<void>();

  void resume() {
    final gate = _gate;
    _gate = null;
    gate?.complete();
  }

  /// Stops taking new items and waits for running handlers to finish.
  Future<void> stop() async {
    queue.close();
    resume();
    await Future.wait(_loops);
  }

  Future<void> _waitWhilePaused() async {
    while (_gate != null) {
      await _gate!.future;
    }
  }

  Future<void> _loop() async {
    while (true) {
      await _waitWhilePaused();
      final item = await queue.take();
      if (item == null) break;
      await _waitWhilePaused();
      _active++;
      try {
        await handler(item);
      } catch (e, st) {
        onError?.call(e, st, item);
      } finally {
        _active--;
      }
    }
  }
}
