import 'dart:io';

import 'package:converter_app/application/export_manager.dart';
import 'package:converter_storage/converter_storage.dart';
import 'package:drift/drift.dart' show Value;
import 'package:drift/native.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:path/path.dart' as p;

class _FakeExporter implements ResultExporter {
  final saved = <String>[];
  bool failNext = false;

  @override
  Future<String> save(String path, {String? mimeType}) async {
    if (failNext) {
      failNext = false;
      throw Exception('disk full');
    }
    saved.add('$path|$mimeType');
    return 'Download/FileConverter/${p.basename(path)}';
  }
}

void main() {
  late AppDatabase db;
  late Directory tmp;
  late _FakeExporter exporter;
  late ExportManager manager;

  Future<void> task(String id, TaskStatus status, {bool withFile = true, String? note}) async {
    final out = p.join(tmp.path, '$id.jpg');
    if (withFile) File(out).writeAsStringSync('x');
    await db.tasksDao.enqueue(ConversionTasksCompanion.insert(
      id: id,
      inputPath: '/in/$id.png',
      outputPath: out,
      targetFormat: 'jpeg',
      status: TaskStatus.queued,
      batchId: const Value('b'),
    ));
    await db.tasksDao.markFinished(id, status: status, errorCode: note, errorMessage: note == null ? null : 'n');
  }

  setUp(() {
    db = AppDatabase(NativeDatabase.memory());
    tmp = Directory.systemTemp.createTempSync('export_test');
    exporter = _FakeExporter();
    manager = ExportManager(database: db, exporter: exporter, mimeFor: (_) => 'image/jpeg');
  });

  tearDown(() async {
    await db.close();
    tmp.deleteSync(recursive: true);
  });

  test('exports finished results once and skips everything else', () async {
    await task('ok', TaskStatus.succeeded);
    await task('failed', TaskStatus.failed, note: 'io');
    await task('nogain', TaskStatus.succeeded, note: 'no_gain', withFile: false);
    await task('missing', TaskStatus.succeeded, withFile: false);

    final report = await manager.exportBatch('b');
    expect(report.saved, ['Download/FileConverter/ok.jpg']);
    expect(report.failed, isEmpty);
    expect(exporter.saved.single, endsWith('|image/jpeg'));

    final row = (await db.tasksDao.findById('ok'))!;
    expect(row.errorCode, 'exported');
    expect(row.errorMessage, 'Download/FileConverter/ok.jpg');

    expect((await manager.exportBatch('b')).saved, isEmpty); // not exported twice
  });

  test('a failing file is reported and can be retried', () async {
    await task('a', TaskStatus.succeeded);
    exporter.failNext = true;
    final first = await manager.exportBatch('b');
    expect(first.saved, isEmpty);
    expect(first.failed.single, contains('disk full'));

    final second = await manager.exportBatch('b');
    expect(second.saved, hasLength(1));
  });
}
