import 'dart:async';
import 'dart:collection';
import 'dart:io';

import 'package:converter_bridge/converter_bridge.dart';
import 'package:converter_storage/converter_storage.dart';
import 'package:logging/logging.dart';
import 'package:path/path.dart' as p;

import 'thumbnail_gateway.dart';

/// Disk cache of preview images.
///
/// * One file per `(source path, size)`, validated against the source's
///   modification time (seconds precision, as stored in SQLite).
/// * Concurrent requests for the same preview share one generation; at most
///   [maxConcurrent] generations run at once (rendering can be heavy).
/// * Files that cannot be previewed are remembered for a day (negative cache),
///   so scrolling through a list does not retry them again and again.
/// * [prune] keeps the folder below [maxBytes], deleting the oldest previews first.
///
/// The index lives in the `Thumbnails` table; its `sourcePath` column holds the
/// cache key `"<size>|<source path>"`.
class PreviewCache {
  PreviewCache({
    required AppDatabase database,
    required ThumbnailGateway gateway,
    required Directory directory,
    this.maxBytes = 200 * 1024 * 1024,
    int maxConcurrent = 2,
    Logger? logger,
  })  : _db = database,
        _gateway = gateway,
        _dir = directory,
        _slots = _Semaphore(maxConcurrent),
        _log = logger ?? Logger('PreviewCache');

  final AppDatabase _db;
  final ThumbnailGateway _gateway;
  final Directory _dir;
  final _Semaphore _slots;
  final Logger _log;
  final int maxBytes;

  final Map<String, Future<File?>> _inFlight = {};
  int _generated = 0;

  CacheDao get _cache => _db.cacheDao;

  static String keyFor(String sourcePath, int size) => '$size|$sourcePath';

  /// Preview of [sourcePath] with its longest side at most [size] px, or `null`
  /// if the file is missing or its format cannot be previewed.
  Future<File?> thumbnailFor(String sourcePath, {int size = 256}) async {
    final key = keyFor(sourcePath, size);
    final pending = _inFlight[key];
    if (pending != null) return pending;
    final future = _load(key, sourcePath, size);
    _inFlight[key] = future;
    try {
      return await future;
    } finally {
      _inFlight.removeWhere((k, _) => k == key);
    }
  }

  Future<File?> _load(String key, String sourcePath, int size) async {
    final source = File(sourcePath);
    final FileStat stat;
    try {
      stat = await source.stat();
    } on FileSystemException {
      return null;
    }
    if (stat.type != FileSystemEntityType.file) return null;
    final mtimeSeconds = stat.modified.millisecondsSinceEpoch ~/ 1000;

    final failKey = 'thumb-fail:$key|$mtimeSeconds';
    if (await _cache.getValue(failKey) != null) return null;

    final row = await _cache.findThumbnail(key);
    if (row != null) {
      final file = File(row.thumbPath);
      final fresh = row.sourceModifiedAt.millisecondsSinceEpoch ~/ 1000 == mtimeSeconds;
      if (fresh && await file.exists()) return file;
      await _remove(row.sourcePath, row.thumbPath); // stale: source changed or file vanished
    }

    await _slots.acquire();
    try {
      await _dir.create(recursive: true);
      final base = p.join(_dir.path, _hash('$key|$mtimeSeconds'));
      final path = await _gateway.generate(input: sourcePath, outputBase: base, maxSize: size);
      await _cache.putThumbnail(
        sourcePath: key,
        thumbPath: path,
        width: size,
        height: size,
        sourceModifiedAt: stat.modified,
      );
      if (++_generated % 25 == 0) unawaited(prune());
      return File(path);
    } on ConverterException catch (e) {
      _log.fine('No preview for $sourcePath: ${e.code}');
      await _cache.putValue(failKey, e.code, ttl: const Duration(days: 1));
      return null;
    } catch (e, st) {
      _log.warning('Preview failed for $sourcePath', e, st);
      return null;
    } finally {
      _slots.release();
    }
  }

  Future<void> _remove(String key, String thumbPath) async {
    try {
      await File(thumbPath).delete();
    } on FileSystemException {
      // already gone
    }
    await _cache.removeThumbnail(key);
  }

  /// Forgets every cached size of [sourcePath] (e.g. after the file was replaced).
  Future<void> invalidate(String sourcePath, {Iterable<int> sizes = const [64, 96, 128, 256, 512]}) async {
    for (final size in sizes) {
      final key = keyFor(sourcePath, size);
      final row = await _cache.findThumbnail(key);
      if (row != null) await _remove(key, row.thumbPath);
    }
  }

  /// Deletes the oldest previews until the cache is below 80% of [maxBytes];
  /// returns how many were removed.
  Future<int> prune() async {
    final rows = (await _cache.allThumbnails())..sort((a, b) => a.createdAt.compareTo(b.createdAt));
    final sizes = <String, int>{};
    var total = 0;
    final orphans = <String>[];
    for (final r in rows) {
      final f = File(r.thumbPath);
      if (await f.exists()) {
        final n = await f.length();
        sizes[r.sourcePath] = n;
        total += n;
      } else {
        orphans.add(r.sourcePath);
      }
    }
    if (orphans.isNotEmpty) await _cache.removeThumbnails(orphans);

    var removed = orphans.length;
    final target = (maxBytes * 0.8).floor();
    if (total > maxBytes) {
      for (final r in rows) {
        if (total <= target) break;
        final n = sizes[r.sourcePath];
        if (n == null) continue;
        await _remove(r.sourcePath, r.thumbPath);
        total -= n;
        removed++;
      }
    }
    await _cache.purgeExpired();
    return removed;
  }

  /// Deletes all previews and the index.
  Future<void> clear() async {
    for (final r in await _cache.allThumbnails()) {
      await _remove(r.sourcePath, r.thumbPath);
    }
  }

  /// Stable 64-bit-ish hex name (String.hashCode is not stable between runs).
  static String _hash(String s) {
    var a = 0x811c9dc5;
    var b = 0x01000193;
    for (final c in s.codeUnits) {
      a = ((a ^ c) * 0x01000193) & 0xffffffff;
      b = ((b + c) * 0x9e3779b1) & 0xffffffff;
    }
    return a.toRadixString(16).padLeft(8, '0') + b.toRadixString(16).padLeft(8, '0');
  }
}

class _Semaphore {
  _Semaphore(this._free);
  int _free;
  final Queue<Completer<void>> _waiters = Queue();

  Future<void> acquire() {
    if (_free > 0) {
      _free--;
      return Future.value();
    }
    final c = Completer<void>();
    _waiters.add(c);
    return c.future;
  }

  void release() {
    if (_waiters.isNotEmpty) {
      _waiters.removeFirst().complete();
    } else {
      _free++;
    }
  }
}
