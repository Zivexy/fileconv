import 'dart:io';

import 'package:converter_app/application/converter_controller.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:path/path.dart' as p;

void main() {
  late Directory tmp;
  late List<StartRequest> started;

  setUp(() {
    tmp = Directory.systemTemp.createTempSync('controller_test');
    started = [];
  });
  tearDown(() => tmp.deleteSync(recursive: true));

  String file(String name) {
    final f = File(p.join(tmp.path, name))..writeAsStringSync('data');
    return f.path;
  }

  ConverterController controller({Set<String> compressible = const {'jpeg'}}) => ConverterController(
        detect: (path) async {
          if (path.endsWith('.png')) return 'png';
          if (path.endsWith('.jpg')) return 'jpeg';
          if (path.endsWith('.mp3')) return 'mp3';
          throw StateError('unknown');
        },
        reachable: (format) async => switch (format) {
          'png' => ['jpeg', 'webp', 'pdf'],
          'jpeg' => ['png', 'webp', 'pdf'],
          'mp3' => ['wav', 'flac'],
          _ => <String>[],
        },
        compressibleFormats: () => compressible,
        start: (r) async {
          started.add(r);
          return StartOutcome(batchId: 'b1', queued: r.inputs.length);
        },
        defaultOutputDir: '/out',
      );

  test('offers the targets all selected files have in common', () async {
    final c = controller();
    await c.addFiles([file('a.png'), file('b.jpg')]);
    expect(c.targets, ['pdf', 'webp']);

    await c.addFiles([file('c.mp3')]);
    expect(c.targets, isEmpty);
    expect(c.blockers.single, contains('no common target'));

    c.removeFile(p.join(tmp.path, 'c.mp3'));
    expect(c.targets, ['pdf', 'webp']);
  });

  test('start needs files, a target and detected formats', () async {
    final c = controller();
    expect(c.canStart, isFalse);
    await c.addFiles([file('a.png'), file('a.png')]); // duplicates are ignored
    expect(c.files, hasLength(1));
    expect(c.blockers, ['Choose a target format']);

    c.setTarget('pdf');
    expect(c.canStart, isTrue);
    await c.start();
    expect(started.single.target, 'pdf');
    expect(started.single.outputDir, isNull); // next to the original by default
    expect(c.batchId, 'b1');
    expect(c.canStart, isFalse); // a batch is running

    c.newConversion();
    expect(c.files, isEmpty);
    expect(c.batchId, isNull);
  });

  test('target is dropped when it stops being valid; unknown files block', () async {
    final c = controller();
    await c.addFiles([file('a.png')]);
    c.setTarget('pdf');
    await c.addFiles([file('m.mp3')]);
    expect(c.target, isNull);

    c.removeFile(p.join(tmp.path, 'm.mp3'));
    await c.addFiles([file('x.bin')]);
    expect(c.blockers.single, contains('unknown format'));
  });

  test('compress mode and custom output folder', () async {
    final c = controller();
    await c.addFiles([file('a.jpg'), file('b.png')]);
    c.setMode(ConverterMode.compress);
    expect(c.blockers.single, contains('cannot be compressed'));

    c.removeFile(p.join(tmp.path, 'b.png'));
    c.setSaveNextToOriginal(false);
    c.setOutputDir('/somewhere');
    c.setPreset('small');
    c.setKeepMetadata(false);
    await c.start();
    final r = started.single;
    expect(r.mode, ConverterMode.compress);
    expect(r.outputDir, '/somewhere');
    expect(r.preset, 'small');
    expect(r.keepMetadata, isFalse);
  });
}
