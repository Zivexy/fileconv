import 'package:converter_bridge/converter_bridge.dart';

/// What the cache needs from the conversion core.
abstract interface class ThumbnailGateway {
  /// Writes a preview next to [outputBase] (no extension) and returns the final path.
  /// Throws [ConverterException] if the format is unsupported or rendering fails.
  Future<String> generate({
    required String input,
    required String outputBase,
    required int maxSize,
  });
}

class EngineThumbnailGateway implements ThumbnailGateway {
  const EngineThumbnailGateway(this._engine);
  final ConverterEngine _engine;

  @override
  Future<String> generate({required String input, required String outputBase, required int maxSize}) async =>
      (await _engine.generateThumbnail(input, outputBase, maxSize: maxSize)).path;
}
