import 'package:flutter/services.dart';
import 'package:path/path.dart' as p;

import 'export_manager.dart';

/// Saves files into `Download/FileConverter` through MediaStore (Android 10+),
/// which needs no permissions. The native side lives in `MainActivity.kt`
/// (installed by `scripts/patch_android_exporter.sh`).
class AndroidDownloadsExporter implements ResultExporter {
  const AndroidDownloadsExporter({this.folder = 'FileConverter'});

  static const _channel = MethodChannel('dev.fileconv/exporter');
  final String folder;

  @override
  Future<String> save(String path, {String? mimeType}) async {
    try {
      final where = await _channel.invokeMethod<String>('saveToDownloads', {
        'path': path,
        'name': p.basename(path),
        'mime': mimeType ?? 'application/octet-stream',
        'folder': folder,
      });
      return where ?? 'Download/$folder/${p.basename(path)}';
    } on PlatformException catch (e) {
      throw Exception(e.message ?? e.code);
    }
  }
}
