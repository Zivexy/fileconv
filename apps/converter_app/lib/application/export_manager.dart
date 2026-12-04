import 'dart:io';

import 'package:converter_storage/converter_storage.dart';
import 'package:path/path.dart' as p;

/// Copies a finished file somewhere the user can reach it.
abstract interface class ResultExporter {
  /// Returns a human-readable location, e.g. `Download/FileConverter/photo.jpg`.
  Future<String> save(String path, {String? mimeType});
}

class ExportReport {
  const ExportReport(this.saved, this.failed);

  /// Locations of the exported files.
  final List<String> saved;

  /// `file: reason` for every file that could not be exported.
  final List<String> failed;
}

/// Exports the results of a batch (e.g. to the public Downloads folder on Android,
/// where the app's private output folder cannot be opened by the user).
///
/// Exported tasks get the note `exported` (message = location), so nothing is
/// exported twice; discarded results (`no_gain`) and failed tasks are skipped.
class ExportManager {
  ExportManager({
    required AppDatabase database,
    required ResultExporter exporter,
    String? Function(String path)? mimeFor,
  })  : _db = database,
        _exporter = exporter,
        _mimeFor = mimeFor;

  final AppDatabase _db;
  final ResultExporter _exporter;
  final String? Function(String path)? _mimeFor;

  Future<ExportReport> exportBatch(String batchId) async {
    final saved = <String>[];
    final failed = <String>[];
    for (final t in await _db.tasksDao.batchTasks(batchId)) {
      if (t.status != TaskStatus.succeeded || t.errorCode == 'no_gain' || t.errorCode == 'exported') continue;
      if (!await File(t.outputPath).exists()) continue;
      try {
        final where = await _exporter.save(t.outputPath, mimeType: _mimeFor?.call(t.outputPath));
        await _db.tasksDao.annotate(t.id, code: 'exported', message: where);
        saved.add(where);
      } catch (e) {
        failed.add('${p.basename(t.outputPath)}: $e');
      }
    }
    return ExportReport(saved, failed);
  }
}
