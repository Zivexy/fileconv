import 'package:converter_preview/converter_preview.dart';
import 'package:converter_storage/converter_storage.dart';
import 'package:converter_tasks/converter_tasks.dart';
import 'package:material_ui/material_ui.dart';
import 'package:path/path.dart' as p;

import 'thumbnail_view.dart';

/// One conversion task: preview, state, progress bar, cancel / retry.
class TaskTile extends StatelessWidget {
  const TaskTile({super.key, required this.task, required this.manager, required this.previews});

  final ConversionTask task;
  final TaskManager manager;
  final PreviewCache previews;

  @override
  Widget build(BuildContext context) {
    final t = task;
    final active = t.status.isActive;
    final detail = switch (t.status) {
      TaskStatus.queued =>
        t.nextRetryAt != null ? 'retry ${t.attempt + 1} pending: ${t.errorMessage ?? ''}' : 'queued',
      TaskStatus.running => '${(t.progress * 100).toStringAsFixed(0)}% (attempt ${t.attempt})',
      TaskStatus.succeeded => switch (t.errorCode) {
          'no_gain' => 'no gain: original kept (${t.errorMessage ?? ''})',
          'exported' => 'saved to ${t.errorMessage ?? 'Downloads'}',
          _ => 'done -> ${p.basename(t.outputPath)}',
        },
      TaskStatus.failed => 'failed [${t.errorCode}] ${t.errorMessage ?? ''}',
      TaskStatus.cancelled => 'cancelled',
    };
    return ListTile(
      leading: ThumbnailView(path: t.inputPath, cache: previews),
      title: Text('${p.basename(t.inputPath)} -> ${t.targetFormat}'),
      subtitle: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(detail, maxLines: 3, overflow: TextOverflow.ellipsis),
          if (t.status == TaskStatus.running) LinearProgressIndicator(value: t.progress),
        ],
      ),
      trailing: active
          ? IconButton(
              tooltip: 'Cancel',
              icon: const Icon(Icons.cancel_outlined),
              onPressed: () => manager.cancel(t.id),
            )
          : t.status == TaskStatus.succeeded
              ? const Icon(Icons.check_circle_outline)
              : IconButton(
                  tooltip: 'Retry',
                  icon: const Icon(Icons.refresh),
                  onPressed: () => manager.retry(t.id),
                ),
    );
  }
}
