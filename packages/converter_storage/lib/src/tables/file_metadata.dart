import 'package:drift/drift.dart';

/// Cached facts about files we have looked at (format detection results).
class FileMetadataEntries extends Table {
  TextColumn get path => text()();
  IntColumn get sizeBytes => integer()();
  DateTimeColumn get modifiedAt => dateTime()();
  TextColumn get detectedFormat => text().nullable()();
  TextColumn get mimeType => text().nullable()();
  TextColumn get confidence => text().nullable()();
  DateTimeColumn get updatedAt => dateTime().withDefault(currentDateAndTime)();

  @override
  Set<Column> get primaryKey => {path};
}
