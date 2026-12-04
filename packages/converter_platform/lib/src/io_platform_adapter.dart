import 'dart:io';

import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';

import 'platform_adapter.dart';

/// `dart:io` + `path_provider` implementation for Windows, Linux and Android.
class IoPlatformAdapter implements PlatformAdapter {
  const IoPlatformAdapter();

  @override
  PlatformKind get kind {
    if (Platform.isAndroid) return PlatformKind.android;
    if (Platform.isWindows) return PlatformKind.windows;
    if (Platform.isLinux) return PlatformKind.linux;
    if (Platform.isMacOS) return PlatformKind.macos;
    if (Platform.isIOS) return PlatformKind.ios;
    return PlatformKind.other;
  }

  @override
  bool get supportsProcessSpawn =>
      kind != PlatformKind.android && kind != PlatformKind.ios;

  @override
  Future<PlatformPaths> resolvePaths() async {
    final support = await getApplicationSupportDirectory();
    final cache = await getApplicationCacheDirectory();
    final temp = await getTemporaryDirectory();

    final binDirs = <Directory>[];
    if (supportsProcessSpawn) {
      // Tools shipped next to the executable: <app>/engines
      final exeDir = File(Platform.resolvedExecutable).parent;
      binDirs.add(Directory(p.join(exeDir.path, 'engines')));
    }

    return PlatformPaths(
      appData: support,
      cache: Directory(p.join(cache.path, 'file_converter')),
      temp: Directory(p.join(temp.path, 'file_converter')),
      logs: Directory(p.join(support.path, 'logs')),
      binDirs: binDirs,
    );
  }

  @override
  Future<void> ensureDirectories(PlatformPaths paths) async {
    for (final dir in [paths.appData, paths.cache, paths.temp, paths.logs]) {
      await dir.create(recursive: true);
    }
  }
}
