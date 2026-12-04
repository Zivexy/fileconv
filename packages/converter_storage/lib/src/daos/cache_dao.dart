import 'package:drift/drift.dart';

import '../database.dart';
import '../tables/cache.dart';

part 'cache_dao.g.dart';

@DriftAccessor(tables: [CacheEntries, Thumbnails])
class CacheDao extends DatabaseAccessor<AppDatabase> with _$CacheDaoMixin {
  CacheDao(super.attachedDatabase);

  // ---- key/value cache ----

  Future<String?> getValue(String key) async {
    final row = await (select(cacheEntries)
          ..where((t) => t.cacheKey.equals(key)))
        .getSingleOrNull();
    if (row == null) return null;
    final expires = row.expiresAt;
    if (expires != null && expires.isBefore(DateTime.now())) {
      await (delete(cacheEntries)..where((t) => t.cacheKey.equals(key))).go();
      return null;
    }
    return row.cacheValue;
  }

  Future<void> putValue(String key, String value, {Duration? ttl}) =>
      into(cacheEntries).insertOnConflictUpdate(
        CacheEntriesCompanion.insert(
          cacheKey: key,
          cacheValue: value,
          createdAt: Value(DateTime.now()),
          expiresAt: Value(ttl == null ? null : DateTime.now().add(ttl)),
        ),
      );

  Future<int> removeValue(String key) =>
      (delete(cacheEntries)..where((t) => t.cacheKey.equals(key))).go();

  Future<int> purgeExpired() => (delete(cacheEntries)
        ..where((t) =>
            t.expiresAt.isNotNull() &
            t.expiresAt.isSmallerThanValue(DateTime.now())))
      .go();

  // ---- thumbnails ----

  Future<void> putThumbnail({
    required String sourcePath,
    required String thumbPath,
    required int width,
    required int height,
    required DateTime sourceModifiedAt,
  }) =>
      into(thumbnails).insertOnConflictUpdate(
        ThumbnailsCompanion.insert(
          sourcePath: sourcePath,
          thumbPath: thumbPath,
          width: width,
          height: height,
          sourceModifiedAt: sourceModifiedAt,
        ),
      );

  Future<Thumbnail?> findThumbnail(String sourcePath) => (select(thumbnails)
        ..where((t) => t.sourcePath.equals(sourcePath)))
      .getSingleOrNull();

  Future<int> removeThumbnail(String sourcePath) =>
      (delete(thumbnails)..where((t) => t.sourcePath.equals(sourcePath))).go();

  Future<int> removeThumbnails(Iterable<String> keys) =>
      (delete(thumbnails)..where((t) => t.sourcePath.isIn(keys.toList()))).go();

  /// All thumbnail rows, so the caller can delete the files before pruning.
  Future<List<Thumbnail>> allThumbnails() => select(thumbnails).get();
}
