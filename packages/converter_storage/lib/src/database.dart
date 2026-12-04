import 'dart:io';

import 'package:drift/drift.dart';
import 'package:drift_flutter/drift_flutter.dart';

import 'daos/batches_dao.dart';
import 'daos/cache_dao.dart';
import 'daos/file_metadata_dao.dart';
import 'daos/tasks_dao.dart';
import 'tables/batches.dart';
import 'tables/cache.dart';
import 'tables/conversion_tasks.dart';
import 'tables/file_metadata.dart';

part 'database.g.dart';

@DriftDatabase(
  tables: [
    ConversionTasks,
    ConversionBatches,
    FileMetadataEntries,
    CacheEntries,
    Thumbnails,
  ],
  daos: [TasksDao, BatchesDao, FileMetadataDao, CacheDao],
)
class AppDatabase extends _$AppDatabase {
  AppDatabase(super.executor);

  /// Opens (or creates) the database at [file] on Windows, Linux and Android.
  factory AppDatabase.open(File file) => AppDatabase(
        driftDatabase(
          name: 'converter',
          native: DriftNativeOptions(databasePath: () async => file.path),
        ),
      );

  @override
  int get schemaVersion => 2;

  @override
  MigrationStrategy get migration => MigrationStrategy(
        onCreate: (m) => m.createAll(),
        onUpgrade: (m, from, to) async {
          if (from < 2) {
            await m.createTable(conversionBatches);
            await m.addColumn(conversionTasks, conversionTasks.batchId);
            await m.addColumn(conversionTasks, conversionTasks.attempt);
            await m.addColumn(conversionTasks, conversionTasks.priority);
            await m.addColumn(conversionTasks, conversionTasks.nextRetryAt);
            await m.createIndex(Index('conversion_tasks_batch',
                'CREATE INDEX conversion_tasks_batch ON conversion_tasks (batch_id)'));
          }
        },
        beforeOpen: (details) async {
          await customStatement('PRAGMA foreign_keys = ON');
        },
      );
}
