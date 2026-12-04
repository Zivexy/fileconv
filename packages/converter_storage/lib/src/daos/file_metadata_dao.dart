import 'package:drift/drift.dart';

import '../database.dart';
import '../tables/file_metadata.dart';

part 'file_metadata_dao.g.dart';

@DriftAccessor(tables: [FileMetadataEntries])
class FileMetadataDao extends DatabaseAccessor<AppDatabase>
    with _$FileMetadataDaoMixin {
  FileMetadataDao(super.attachedDatabase);

  Future<void> upsert({
    required String path,
    required int sizeBytes,
    required DateTime modifiedAt,
    String? detectedFormat,
    String? mimeType,
    String? confidence,
  }) =>
      into(fileMetadataEntries).insertOnConflictUpdate(
        FileMetadataEntriesCompanion.insert(
          path: path,
          sizeBytes: sizeBytes,
          modifiedAt: modifiedAt,
          detectedFormat: Value(detectedFormat),
          mimeType: Value(mimeType),
          confidence: Value(confidence),
          updatedAt: Value(DateTime.now()),
        ),
      );

  /// Returns the cached entry only if the file looks unchanged
  /// (same size and same modification time, compared at 1 s precision).
  Future<FileMetadataEntry?> findFresh({
    required String path,
    required int sizeBytes,
    required DateTime modifiedAt,
  }) async {
    final row = await (select(fileMetadataEntries)
          ..where((t) => t.path.equals(path)))
        .getSingleOrNull();
    if (row == null) return null;
    final sameSize = row.sizeBytes == sizeBytes;
    final sameTime = row.modifiedAt.millisecondsSinceEpoch ~/ 1000 ==
        modifiedAt.millisecondsSinceEpoch ~/ 1000;
    return sameSize && sameTime ? row : null;
  }

  Future<int> remove(String path) =>
      (delete(fileMetadataEntries)..where((t) => t.path.equals(path))).go();

  Future<int> deleteOlderThan(DateTime cutoff) => (delete(fileMetadataEntries)
        ..where((t) => t.updatedAt.isSmallerThanValue(cutoff)))
      .go();
}
