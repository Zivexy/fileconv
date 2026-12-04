import 'dart:async';
import 'dart:collection';

/// Async priority queue: higher priority first, FIFO among equal priorities.
class PriorityTaskQueue<T extends Object> {
  final List<_Entry<T>> _items = [];
  final Queue<Completer<T?>> _waiters = Queue();
  bool _closed = false;

  int get length => _items.length;
  bool get isEmpty => _items.isEmpty;
  bool get isClosed => _closed;

  void add(T item, {int priority = 0}) {
    if (_closed) return;
    if (_waiters.isNotEmpty) {
      _waiters.removeFirst().complete(item);
      return;
    }
    var i = _items.length;
    while (i > 0 && _items[i - 1].priority < priority) {
      i--;
    }
    _items.insert(i, _Entry(item, priority));
  }

  /// Next item, or `null` once the queue is closed (items still queued stay
  /// untouched; they remain persisted as `queued` in the database).
  Future<T?> take() {
    if (_closed) return Future.value(null);
    if (_items.isNotEmpty) return Future.value(_items.removeAt(0).item);
    final waiter = Completer<T?>();
    _waiters.add(waiter);
    return waiter.future;
  }

  bool contains(T item) => _items.any((e) => e.item == item);

  /// Removes a not-yet-taken item. Returns `false` if it was not queued.
  bool remove(T item) {
    final i = _items.indexWhere((e) => e.item == item);
    if (i < 0) return false;
    _items.removeAt(i);
    return true;
  }

  /// Wakes all waiting consumers with `null`; no new items are accepted.
  void close() {
    _closed = true;
    for (final w in _waiters) {
      w.complete(null);
    }
    _waiters.clear();
  }
}

class _Entry<T> {
  _Entry(this.item, this.priority);
  final T item;
  final int priority;
}
