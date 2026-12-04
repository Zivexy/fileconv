import 'dart:io';

import 'package:converter_preview/converter_preview.dart';
import 'package:material_ui/material_ui.dart';

/// Preview of a file (falls back to a generic icon when none can be made).
class ThumbnailView extends StatefulWidget {
  const ThumbnailView({super.key, required this.path, required this.cache, this.size = 48});

  final String path;
  final PreviewCache cache;

  /// Widget size in logical pixels; the preview is generated at twice that.
  final double size;

  @override
  State<ThumbnailView> createState() => _ThumbnailViewState();
}

class _ThumbnailViewState extends State<ThumbnailView> {
  late Future<File?> _future = _load();

  Future<File?> _load() => widget.cache.thumbnailFor(widget.path, size: (widget.size * 2).round());

  @override
  void didUpdateWidget(ThumbnailView old) {
    super.didUpdateWidget(old);
    if (old.path != widget.path) _future = _load();
  }

  @override
  Widget build(BuildContext context) {
    return SizedBox(
      width: widget.size,
      height: widget.size,
      child: FutureBuilder<File?>(
        future: _future,
        builder: (context, snapshot) {
          final file = snapshot.data;
          if (file == null) return const Icon(Icons.insert_drive_file_outlined);
          return ClipRRect(
            borderRadius: BorderRadius.circular(4),
            child: Image.file(file, fit: BoxFit.cover, cacheWidth: (widget.size * 2).round()),
          );
        },
      ),
    );
  }
}
