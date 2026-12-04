import 'package:drift/drift.dart';

/// Generic key/value cache with optional expiry.
class CacheEntries extends Table {
  TextColumn get cacheKey => text()();
  TextColumn get cacheValue => text()();
  DateTimeColumn get createdAt => dateTime().withDefault(currentDateAndTime)();
  DateTimeColumn get expiresAt => dateTime().nullable()();

  @override
  Set<Column> get primaryKey => {cacheKey};
}

/// Thumbnail files generated for the preview (the image itself lives on disk).
class Thumbnails extends Table {
  TextColumn get sourcePath => text()();
  TextColumn get thumbPath => text()();
  IntColumn get width => integer()();
  IntColumn get height => integer()();
  DateTimeColumn get sourceModifiedAt => dateTime()();
  DateTimeColumn get createdAt => dateTime().withDefault(currentDateAndTime)();

  @override
  Set<Column> get primaryKey => {sourcePath};
}
