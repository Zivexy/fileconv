import 'package:converter_storage/converter_storage.dart';
import 'package:material_ui/material_ui.dart';
import 'package:path/path.dart' as p;

import '../bootstrap.dart';
import 'widgets/task_tile.dart';

/// Developer-oriented task screen: start a batch, watch progress, cancel, retry.
class TasksPage extends StatefulWidget {
  const TasksPage({super.key, required this.container});

  final AppContainer container;

  @override
  State<TasksPage> createState() => _TasksPageState();
}

class _TasksPageState extends State<TasksPage> {
  final _paths = TextEditingController();
  final _target = TextEditingController(text: 'html');
  final _options = TextEditingController();
  bool _failFast = false;
  String _message = '';
  String _preset = '';

  AppContainer get _c => widget.container;

  @override
  void dispose() {
    _paths.dispose();
    _target.dispose();
    _options.dispose();
    super.dispose();
  }

  Map<String, String> _parseOptions(String text) {
    final map = <String, String>{};
    for (final part in text.split(',')) {
      final i = part.indexOf('=');
      if (i > 0) map[part.substring(0, i).trim()] = part.substring(i + 1).trim();
    }
    return map;
  }

  Map<String, String> _withPreset(Map<String, String> options) =>
      _preset.isEmpty ? options : {'quality_preset': _preset, ...options};

  List<String> get _inputs =>
      _paths.text.split('\n').map((l) => l.trim()).where((l) => l.isNotEmpty).toList();

  /// Shrinks the files in place of their format with the selected preset.
  Future<void> _compress() async {
    final inputs = _inputs;
    if (inputs.isEmpty) return;
    try {
      final batch = await _c.compression.compress(
        inputPaths: inputs,
        outputDir: _c.outputDir.path,
        preset: _preset.isEmpty ? 'balanced' : _preset,
        options: _parseOptions(_options.text),
      );
      setState(() {
        _message = '${batch.taskIds.length} queued for compression'
            '${batch.rejected.isEmpty ? '' : ', skipped: ${batch.rejected.map((r) => '${p.basename(r.path)} (${r.code})').join('; ')}'}';
      });
      if (batch.batchId.isEmpty) return;
      await _c.batches.watchSummary(batch.batchId).firstWhere((s) => s.isDone);
      final report = await _c.compression.report(batch.batchId);
      if (!mounted) return;
      setState(() {
        _message = 'Compressed: saved ${report.savedBytes} bytes (${report.savedPercent.toStringAsFixed(1)}%), '
            '${report.failed} failed, ${report.discarded} kept original (no gain)';
      });
    } catch (e) {
      setState(() => _message = 'Error: $e');
    }
  }

  Future<void> _start() async {
    final inputs = _paths.text.split('\n').map((l) => l.trim()).where((l) => l.isNotEmpty).toList();
    if (inputs.isEmpty) return;
    try {
      final result = await _c.batches.createBatch(
        inputPaths: inputs,
        targetFormat: _target.text.trim(),
        outputDir: _c.outputDir.path,
        options: _withPreset(_parseOptions(_options.text)),
        failFast: _failFast,
        label: 'Manual batch',
      );
      setState(() {
        _message = '${result.taskIds.length} queued'
            '${result.rejected.isEmpty ? '' : ', rejected: ${result.rejected.map((r) => '${p.basename(r.path)} (${r.code})').join('; ')}'}'
            ' - output: ${_c.outputDir.path}';
      });
    } catch (e) {
      setState(() => _message = 'Error: $e');
    }
  }

  @override
  Widget build(BuildContext context) {
    final tasks = _c.tasks;
    return Scaffold(
      appBar: AppBar(
        title: const Text('Tasks'),
        actions: [
          IconButton(
            tooltip: tasks.isPaused ? 'Resume queue' : 'Pause queue',
            icon: Icon(tasks.isPaused ? Icons.play_arrow : Icons.pause),
            onPressed: () => setState(() => tasks.isPaused ? tasks.resume() : tasks.pause()),
          ),
          IconButton(
            tooltip: 'Clear history',
            icon: const Icon(Icons.delete_sweep),
            onPressed: () => tasks.clearHistory(),
          ),
        ],
      ),
      body: Column(
        children: [
          Padding(
            padding: const EdgeInsets.all(12),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                TextField(
                  controller: _paths,
                  minLines: 2,
                  maxLines: 5,
                  decoration: const InputDecoration(
                    labelText: 'Input files (one path per line)',
                    border: OutlineInputBorder(),
                  ),
                ),
                const SizedBox(height: 8),
                Row(children: [
                  Expanded(
                    child: TextField(
                      controller: _target,
                      decoration: const InputDecoration(
                        labelText: 'Target format (html, mp3, png, zip, pdf ...)',
                        border: OutlineInputBorder(),
                      ),
                    ),
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: TextField(
                      controller: _options,
                      decoration: const InputDecoration(
                        labelText: 'Options key=value,key=value',
                        hintText: 'operation=rotate,angle=90',
                        border: OutlineInputBorder(),
                      ),
                    ),
                  ),
                ]),
                Row(children: [
                  const Text('Quality preset: '),
                  DropdownButton<String>(
                    value: _preset,
                    items: [
                      const DropdownMenuItem(value: '', child: Text('none')),
                      for (final id in const ['maximum', 'high', 'balanced', 'small', 'tiny'])
                        DropdownMenuItem(value: id, child: Text(id)),
                    ],
                    onChanged: (v) => setState(() => _preset = v ?? ''),
                  ),
                ]),
                Row(children: [
                  FilledButton(onPressed: _start, child: const Text('Start batch')),
                  const SizedBox(width: 8),
                  OutlinedButton(onPressed: _compress, child: const Text('Compress')),
                  const SizedBox(width: 12),
                  Checkbox(value: _failFast, onChanged: (v) => setState(() => _failFast = v ?? false)),
                  const Text('fail fast'),
                ]),
                if (_message.isNotEmpty) Text(_message),
              ],
            ),
          ),
          const Divider(height: 1),
          Expanded(
            child: StreamBuilder<List<ConversionTask>>(
              stream: tasks.watchAll(),
              builder: (context, snapshot) {
                final rows = snapshot.data ?? const <ConversionTask>[];
                if (rows.isEmpty) return const Center(child: Text('No tasks yet'));
                return ListView.separated(
                  itemCount: rows.length,
                  separatorBuilder: (_, __) => const Divider(height: 1),
                  itemBuilder: (context, i) => TaskTile(task: rows[i], manager: tasks, previews: _c.previews),
                );
              },
            ),
          ),
        ],
      ),
    );
  }
}
