import 'dart:math';

final _random = Random();

/// Short unique id, e.g. `t9x2k4f-1a2b3c4d`. Good enough for local task ids.
String newId([String prefix = 't']) {
  final time = DateTime.now().microsecondsSinceEpoch.toRadixString(36);
  final rnd = _random.nextInt(1 << 31).toRadixString(36);
  return '$prefix$time-$rnd';
}
