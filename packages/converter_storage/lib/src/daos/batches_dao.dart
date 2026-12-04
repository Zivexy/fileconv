import 'package:drift/drift.dart';

import '../database.dart';
import '../tables/batches.dart';
import '../tables/conversion_tasks.dart';

part 'batches_dao.g.dart';

@DriftAccessor(tables: [ConversionBatches, ConversionTasks])
class BatchesDao extends DatabaseAccessor<AppDatabase>
    with _$BatchesDaoMixin {
  BatchesDao(super.attachedDatabase);

  Future<void> create({
    required String id,
    String? label,
    bool failFast = false,
  }) =>
      into(conversionBatches).insert(
        ConversionBatchesCompanion.insert(
          id: id,
          label: Value(label),
          failFast: Value(failFast),
        ),
      );

  Future<ConversionBatch?> find(String id) => (select(conversionBatches)
        ..where((b) => b.id.equals(id)))
      .getSingleOrNull();

  Stream<List<ConversionBatch>> watchRecent({int limit = 50}) =>
      (select(conversionBatches)
            ..orderBy([(b) => OrderingTerm.desc(b.createdAt)])
            ..limit(limit))
          .watch();

  /// Deletes the batch and all its tasks.
  Future<void> remove(String id) => transaction(() async {
        await (delete(conversionTasks)..where((t) => t.batchId.equals(id)))
            .go();
        await (delete(conversionBatches)..where((b) => b.id.equals(id))).go();
      });
}
