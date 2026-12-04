import 'dart:io';

import 'package:converter_bridge/converter_bridge.dart';
import 'package:converter_preview/converter_preview.dart';
import 'package:converter_storage/converter_storage.dart';
import 'package:drift/native.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:path/path.dart' as p;

class _FakeGateway implements ThumbnailGateway {
  int calls = 0;
  int running = 0;
  int maxRunning = 0;
  bool fail = false;
  int bytes = 100;

  @override
  Future<String> generate({required String input, required String outputBase, required int maxSize}) async {
    calls++;
    running++;
    if (running > maxRunning) maxRunning = running;
    await Future<void>.delayed(const Duration(milliseconds: 20));
    running--;
    if (fail) throw const ConverterException('unsupported_operation', 'no preview');
    final path = '$outputBase.png';
    File(path).writeAsBytesSync(List.filled(bytes, 1));
    return path;
  }
}

void main() {
  late AppDatabase db;
  late Directory tmp;
  late _FakeGateway gateway;
  late PreviewCache cache;

  File source(String name, {DateTime? modified}) {
    final f = File(p.join(tmp.path, name))..writeAsStringSync('data');
    if (modified != null) f.setLastModifiedSync(modified);
    return f;
  }

  setUp(() {
    db = AppDatabase(NativeDatabase.memory());
    tmp = Directory.systemTemp.createTempSync('preview_test');
    gateway = _FakeGateway();
    cache = PreviewCache(
      database: db,
      gateway: gateway,
      directory: Directory(p.join(tmp.path, 'cache')),
      maxBytes: 250,
    );
  });

  tearDown(() async {
    await db.close();
    tmp.deleteSync(recursive: true);
  });

  test('generates once, then serves from the cache', () async {
    final src = source('a.png');
    final first = await cache.thumbnailFor(src.path);
    final second = await cache.thumbnailFor(src.path);
    expect(first, isNotNull);
    expect(second!.path, first!.path);
    expect(gateway.calls, 1);

    await cache.thumbnailFor(src.path, size: 64); // another size is another preview
    expect(gateway.calls, 2);
  });

  test('regenerates when the source changed', () async {
    final src = source('b.png', modified: DateTime(2024, 1, 1));
    final first = await cache.thumbnailFor(src.path);
    src.setLastModifiedSync(DateTime(2024, 1, 2));
    final second = await cache.thumbnailFor(src.path);
    expect(gateway.calls, 2);
    expect(second!.path, isNot(first!.path)); // new name: includes the mtime
  });

  test('concurrent requests share one generation and respect the slot limit', () async {
    final src = source('c.png');
    final results = await Future.wait([for (var i = 0; i < 5; i++) cache.thumbnailFor(src.path)]);
    expect(results.every((f) => f != null), isTrue);
    expect(gateway.calls, 1);

    final many = [for (var i = 0; i < 6; i++) source('m$i.png')];
    await Future.wait([for (final f in many) cache.thumbnailFor(f.path)]);
    expect(gateway.maxRunning, lessThanOrEqualTo(2));
  });

  test('unsupported files are remembered; missing files give null', () async {
    final src = source('d.bin');
    gateway.fail = true;
    expect(await cache.thumbnailFor(src.path), isNull);
    gateway.fail = false;
    expect(await cache.thumbnailFor(src.path), isNull); // negative cache
    expect(gateway.calls, 1);
    expect(await cache.thumbnailFor(p.join(tmp.path, 'nope.png')), isNull);
  });

  test('prune removes the oldest previews beyond the size limit', () async {
    gateway.bytes = 100;
    for (var i = 0; i < 4; i++) {
      await cache.thumbnailFor(source('p$i.png').path);
      await Future<void>.delayed(const Duration(milliseconds: 1100)); // createdAt has second precision
    }
    final removed = await cache.prune();
    expect(removed, greaterThanOrEqualTo(2)); // 400 bytes > 250 limit, target 200
    expect((await db.cacheDao.allThumbnails()).length, lessThanOrEqualTo(2));
  });
}
