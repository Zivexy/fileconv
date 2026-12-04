import 'dart:io';

import 'package:converter_bridge/converter_bridge.dart';
import 'package:converter_storage/converter_storage.dart';
import 'package:converter_tasks/converter_tasks.dart';
import 'package:drift/native.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:path/path.dart' as p;

import 'fake_gateway.dart';

Future<void> waitUntil(Future<bool> Function() cond, {int ms = 3000}) async {
  final deadline = DateTime.now().add(Duration(milliseconds: ms));
  while (!await cond()) {
    if (DateTime.now().isAfter(deadline)) fail('condition not met within $ms ms');
    await Future<void>.delayed(const Duration(milliseconds: 10));
  }
}

void main() {
  late AppDatabase db;
  late Directory tmp;
  late TaskManager tasks;
  late CompressionManager compression;
  late List<ConversionRequest> seen;

  File write(String name, int bytes) => File(p.join(tmp.path, name))..writeAsBytesSync(List.filled(bytes, 7));

  setUp(() async {
    db = AppDatabase(NativeDatabase.memory());
    tmp = Directory.systemTemp.createTempSync('compress_test');
    seen = [];
    // the "engine": big.jpg shrinks to 40%, grows.jpg grows by 10%
    final gateway = FakeGateway((r, call, cancelled, progress) async {
      seen.add(r);
      final input = File(r.inputPath).lengthSync();
      final size = r.inputPath.contains('grows') ? (input * 1.1).round() : (input * 0.4).round();
      File(r.outputPath).writeAsBytesSync(List.filled(size, 1));
      return okResult(r);
    });
    tasks = TaskManager(database: db, gateway: gateway, maxConcurrent: 2);
    await tasks.start();
    compression = CompressionManager(
      tasks: tasks,
      batches: BatchManager(tasks: tasks, database: db, extensionFor: (f) => f == 'jpeg' ? 'jpg' : f),
      database: db,
      detectFormat: (path) async {
        if (path.endsWith('.jpg')) return 'jpeg';
        if (path.endsWith('.txt')) return 'txt';
        throw StateError('cannot detect');
      },
      extensionFor: (f) => f == 'jpeg' ? 'jpg' : f,
      compressibleFormats: () => {'jpeg', 'png'},
    );
  });

  tearDown(() async {
    await compression.dispose();
    await tasks.dispose();
    await db.close();
    tmp.deleteSync(recursive: true);
  });

  test('compresses, reports savings and discards results that grew', () async {
    final big = write('big.jpg', 1000);
    final grows = write('grows.jpg', 1000);
    final text = write('note.txt', 10);
    final weird = write('data.xyz', 10);

    final batch = await compression.compress(
      inputPaths: [big.path, grows.path, text.path, weird.path],
      outputDir: p.join(tmp.path, 'out'),
      preset: 'small',
      options: {'metadata': 'strip'},
    );
    expect(batch.taskIds, hasLength(2));
    expect(batch.rejected.map((r) => r.code).toSet(), {'not_compressible', 'unknown_format'});

    // the request carries the operation, preset and caller options
    await waitUntil(() async => seen.length == 2);
    final req = seen.firstWhere((r) => r.inputPath == big.path);
    expect(req.options['operation'], 'compress');
    expect(req.options['quality_preset'], 'small');
    expect(req.options['metadata'], 'strip');
    expect(req.targetFormat, 'jpeg');
    expect(p.basename(req.outputPath), 'big-compressed.jpg');

    await waitUntil(() async {
      final r = await compression.report(batch.batchId);
      return r.items.every((i) => i.status == TaskStatus.succeeded) && r.discarded == 1;
    });
    final report = await compression.report(batch.batchId);
    expect(report.items.firstWhere((i) => i.inputPath == big.path).savedPercent, closeTo(60, 0.1));
    expect(report.savedBytes, 600);
    final worse = report.items.firstWhere((i) => i.inputPath == grows.path);
    expect(worse.discarded, isTrue);
    expect(File(worse.outputPath).existsSync(), isFalse);
  });

  test('nothing to do when no file is compressible', () async {
    final batch = await compression.compress(
      inputPaths: [write('a.txt', 5).path],
      outputDir: p.join(tmp.path, 'out'),
    );
    expect(batch.taskIds, isEmpty);
    expect(batch.batchId, '');
    expect(batch.rejected.single.code, 'not_compressible');
  });
}
