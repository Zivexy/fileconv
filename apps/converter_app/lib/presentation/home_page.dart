import 'dart:io';

import 'package:converter_bridge/converter_bridge.dart' show ConverterEngine, EngineInfo, FormatInfo;
import 'package:converter_storage/converter_storage.dart';
import 'package:converter_tasks/converter_tasks.dart';
import 'package:material_ui/material_ui.dart';
import 'package:path/path.dart' as p;

import '../application/converter_controller.dart';
import '../application/export_manager.dart';
import '../bootstrap.dart';
import 'file_chooser.dart';
import 'tasks_page.dart';
import 'widgets/task_tile.dart';
import 'widgets/thumbnail_view.dart';

/// Main screen: pick files, choose what to do, convert - all in one place.
class HomePage extends StatefulWidget {
  const HomePage({super.key, required this.container, this.chooser = const SystemFileChooser()});

  final AppContainer container;
  final FileChooser chooser;

  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> {
  late final ConverterController _c;
  late List<EngineInfo> _engines = _engine.engines;
  late final Map<String, FormatInfo> _formats = {for (final f in _engine.formats) f.id: f};

  AppContainer get _app => widget.container;
  ConverterEngine get _engine => _app.engine;

  bool get _android => Platform.isAndroid;
  ExportManager? get _exports => _app.exports;
  String? _exportMessage;
  bool _exporting = false;

  static const _presetIds = ['maximum', 'high', 'balanced', 'small', 'tiny'];

  @override
  void initState() {
    super.initState();
    _c = ConverterController(
      detect: (path) async => (await _engine.detectFormat(path)).format,
      reachable: (format) => _engine.reachableTargets(format),
      compressibleFormats: () => _app.compression.supportedFormats,
      start: _start,
      defaultOutputDir: _app.outputDir.path,
      // on Android picked files are cache copies: results go to the app folder instead
      saveNextToOriginal: !Platform.isAndroid,
      onBatchStarted: _autoExport,
    );
  }

  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  // ------------------------------------------------------------------ actions

  Future<StartOutcome> _start(StartRequest r) async {
    final options = {'metadata': r.keepMetadata ? 'keep' : 'strip'};
    String Function(String)? dirFor;
    if (r.outputDir == null) dirFor = (input) => p.dirname(input);

    if (r.mode == ConverterMode.convert) {
      final res = await _app.batches.createBatch(
        inputPaths: r.inputs,
        targetFormat: r.target!,
        outputDir: r.outputDir,
        outputDirFor: dirFor,
        options: {...options, if (r.preset.isNotEmpty) 'quality_preset': r.preset},
        label: 'Convert to ${r.target}',
      );
      return StartOutcome(batchId: res.batchId, queued: res.taskIds.length, rejected: res.rejected);
    }
    final res = await _app.compression.compress(
      inputPaths: r.inputs,
      outputDir: r.outputDir,
      outputDirFor: dirFor,
      preset: r.preset.isEmpty ? 'balanced' : r.preset,
      options: options,
    );
    return StartOutcome(batchId: res.batchId, queued: res.taskIds.length, rejected: res.rejected);
  }

  /// Android: once the batch is done, copy the results to Download/FileConverter.
  Future<void> _autoExport(String batchId) async {
    if (_exports == null) return;
    try {
      await _app.batches.watchSummary(batchId).firstWhere((s) => s.isDone);
    } catch (_) {
      return; // stream ended without a finished state
    }
    await _export(batchId);
  }

  Future<void> _export(String batchId) async {
    final exports = _exports;
    if (exports == null || !mounted) return;
    setState(() => _exporting = true);
    final report = await exports.exportBatch(batchId);
    if (!mounted) return;
    setState(() {
      _exporting = false;
      final failed = report.failed.isEmpty ? '' : ' Failed: ${report.failed.join('; ')}';
      _exportMessage = report.saved.isEmpty && report.failed.isEmpty
          ? null
          : 'Saved ${report.saved.length} file(s) to Download/FileConverter.$failed';
    });
  }

  Future<void> _pickFiles() async => _c.addFiles(await widget.chooser.pickFiles());

  Future<void> _pickFolder() async {
    final dir = await widget.chooser.pickDirectory();
    if (dir != null) _c.setOutputDir(dir);
  }

  Future<void> _rescanTools() async {
    final engines = await _engine.refreshEngines();
    await _c.refreshTargets();
    if (mounted) setState(() => _engines = engines);
  }

  // ------------------------------------------------------------------ helpers

  String _formatLabel(String id) {
    final f = _formats[id];
    return f == null ? id : '${f.name} (.${f.extensions.first})';
  }

  String _presetLabel(String id) {
    for (final preset in _engine.presets) {
      if (preset.id == id) return '$id - ${preset.description}';
    }
    return id;
  }

  static String _humanSize(int bytes) {
    if (bytes < 1024) return '$bytes B';
    final kb = bytes / 1024;
    if (kb < 1024) return '${kb.toStringAsFixed(0)} KB';
    final mb = kb / 1024;
    if (mb < 1024) return '${mb.toStringAsFixed(1)} MB';
    return '${(mb / 1024).toStringAsFixed(2)} GB';
  }

  // -------------------------------------------------------------------- build

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: const Text('File Converter'),
        actions: [
          TextButton.icon(
            icon: const Icon(Icons.list_alt),
            label: const Text('Tasks'),
            onPressed: () => Navigator.of(context).push(
              MaterialPageRoute<void>(builder: (_) => TasksPage(container: _app)),
            ),
          ),
        ],
      ),
      body: ListenableBuilder(
        listenable: _c,
        builder: (context, _) => ListView(
          padding: const EdgeInsets.all(16),
          children: [
            if (_c.hasBatch)
              ..._progressSection(context)
            else ...[
              _filesCard(context),
              const SizedBox(height: 12),
              _actionCard(context),
              const SizedBox(height: 12),
              _optionsCard(context),
              const SizedBox(height: 12),
              _startSection(context),
            ],
            const SizedBox(height: 16),
            _toolsSection(context),
          ],
        ),
      ),
    );
  }

  Widget _card(BuildContext context, String title, List<Widget> children, {Widget? trailing}) {
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(children: [
              Text(title, style: Theme.of(context).textTheme.titleMedium),
              const Spacer(),
              if (trailing != null) trailing,
            ]),
            const SizedBox(height: 8),
            ...children,
          ],
        ),
      ),
    );
  }

  Widget _filesCard(BuildContext context) {
    return _card(
      context,
      '1. Files',
      [
        FilledButton.icon(
          onPressed: _pickFiles,
          icon: const Icon(Icons.add),
          label: const Text('Add files...'),
        ),
        if (_c.files.isEmpty)
          const Padding(
            padding: EdgeInsets.only(top: 8),
            child: Text('No files selected yet.'),
          ),
        for (final f in _c.files) _fileTile(f),
      ],
      trailing: _c.files.isEmpty ? null : TextButton(onPressed: _c.clearFiles, child: const Text('Clear')),
    );
  }

  Widget _fileTile(SelectedFile f) {
    final String detail;
    if (f.detecting) {
      detail = 'Detecting format...';
    } else if (f.format == null) {
      detail = 'Unknown format';
    } else {
      final note = _c.mode == ConverterMode.compress && !_c.isCompressible(f) ? ' - cannot be compressed' : '';
      detail = '${_formatLabel(f.format!)} - ${_humanSize(f.sizeBytes)}$note';
    }
    return ListTile(
      dense: true,
      contentPadding: EdgeInsets.zero,
      leading: ThumbnailView(path: f.path, cache: _app.previews, size: 40),
      title: Text(p.basename(f.path), maxLines: 1, overflow: TextOverflow.ellipsis),
      subtitle: Text(detail),
      trailing: IconButton(
        tooltip: 'Remove',
        icon: const Icon(Icons.close),
        onPressed: () => _c.removeFile(f.path),
      ),
    );
  }

  Widget _actionCard(BuildContext context) {
    final targets = _c.targets;
    return _card(context, '2. What to do', [
      Row(children: [
        ChoiceChip(
          label: const Text('Convert'),
          selected: _c.mode == ConverterMode.convert,
          onSelected: (_) => _c.setMode(ConverterMode.convert),
        ),
        const SizedBox(width: 8),
        ChoiceChip(
          label: const Text('Compress'),
          selected: _c.mode == ConverterMode.compress,
          onSelected: (_) => _c.setMode(ConverterMode.compress),
        ),
      ]),
      const SizedBox(height: 8),
      if (_c.mode == ConverterMode.convert)
        Row(children: [
          const Text('Convert to: '),
          DropdownButton<String>(
            value: _c.target,
            hint: Text(_c.files.isEmpty ? 'add files first' : 'choose a format'),
            items: [
              for (final t in targets) DropdownMenuItem(value: t, child: Text(_formatLabel(t))),
            ],
            onChanged: targets.isEmpty ? null : _c.setTarget,
          ),
        ])
      else
        Text(
          'Makes each file smaller in its own format. Available for: '
          '${(_app.compression.supportedFormats.toList()..sort()).join(', ')}',
        ),
    ]);
  }

  Widget _optionsCard(BuildContext context) {
    return _card(context, '3. Options', [
      Row(children: [
        const Text('Quality preset: '),
        Flexible(
          child: DropdownButton<String>(
            isExpanded: true,
            value: _c.preset,
            items: [
              const DropdownMenuItem(value: '', child: Text('default')),
              for (final id in _presetIds) DropdownMenuItem(value: id, child: Text(_presetLabel(id))),
            ],
            onChanged: (v) => _c.setPreset(v ?? ''),
          ),
        ),
      ]),
      CheckboxListTile(
        dense: true,
        contentPadding: EdgeInsets.zero,
        value: _c.keepMetadata,
        onChanged: (v) => _c.setKeepMetadata(v ?? true),
        title: const Text('Keep metadata (EXIF, tags, cover art)'),
      ),
      if (_android)
        const Padding(
          padding: EdgeInsets.only(top: 4),
          child: Text('Results are saved to Download/FileConverter when the job finishes.'),
        )
      else ...[
      CheckboxListTile(
          dense: true,
          contentPadding: EdgeInsets.zero,
          value: _c.saveNextToOriginal,
          onChanged: (v) => _c.setSaveNextToOriginal(v ?? true),
          title: const Text('Save next to the original files'),
        ),
        if (!_c.saveNextToOriginal)
          Row(children: [
            Expanded(child: Text(_c.outputDir, maxLines: 1, overflow: TextOverflow.ellipsis)),
            OutlinedButton(onPressed: _pickFolder, child: const Text('Change...')),
          ]),
      ],
    ]);
  }

  Widget _startSection(BuildContext context) {
    final n = _c.files.length;
    final verb = _c.mode == ConverterMode.convert ? 'Convert' : 'Compress';
    final blockers = _c.blockers;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        FilledButton.icon(
          onPressed: _c.canStart ? _c.start : null,
          icon: _c.starting
              ? const SizedBox(width: 16, height: 16, child: CircularProgressIndicator(strokeWidth: 2))
              : const Icon(Icons.play_arrow),
          label: Text(n == 0 ? verb : '$verb $n file${n == 1 ? '' : 's'}'),
        ),
        if (n > 0 && blockers.isNotEmpty)
          Padding(padding: const EdgeInsets.only(top: 8), child: Text(blockers.join('\n'))),
        if (_c.message != null) Padding(padding: const EdgeInsets.only(top: 8), child: Text(_c.message!)),
      ],
    );
  }

  List<Widget> _progressSection(BuildContext context) {
    final id = _c.batchId!;
    return [
      _card(context, 'Progress', [
        StreamBuilder<BatchSummary>(
          stream: _app.batches.watchSummary(id),
          builder: (context, snapshot) {
            final s = snapshot.data;
            return Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(s == null
                    ? 'Starting...'
                    : '${s.finished} of ${s.total} finished'
                        '${s.failed > 0 ? ' - ${s.failed} failed' : ''}'
                        '${s.cancelled > 0 ? ' - ${s.cancelled} cancelled' : ''}'),
                const SizedBox(height: 8),
                LinearProgressIndicator(value: s?.progress),
                const SizedBox(height: 12),
                Wrap(spacing: 8, children: [
                  if (s == null || !s.isDone)
                    OutlinedButton(onPressed: () => _app.batches.cancel(id), child: const Text('Cancel all')),
                  if (s != null && s.hasFailures)
                    OutlinedButton(onPressed: () => _app.batches.retryFailed(id), child: const Text('Retry failed')),
                  if (_exports != null && (s?.isDone ?? false))
                    OutlinedButton(
                      onPressed: _exporting ? null : () => _export(id),
                      child: Text(_exporting ? 'Saving...' : 'Save to Downloads'),
                    ),
                  FilledButton(
                    onPressed: () {
                      _exportMessage = null;
                      _c.newConversion();
                    },
                    child: const Text('New conversion'),
                  ),
                ]),
              ],
            );
          },
        ),
        if (_c.message != null) Padding(padding: const EdgeInsets.only(top: 8), child: Text(_c.message!)),
        if (_exportMessage != null) Padding(padding: const EdgeInsets.only(top: 8), child: Text(_exportMessage!)),
      ]),
      const SizedBox(height: 12),
      StreamBuilder<List<ConversionTask>>(
        stream: _app.batches.watchTasks(id),
        builder: (context, snapshot) {
          final rows = snapshot.data ?? const <ConversionTask>[];
          return Card(
            child: Column(
              children: [
                for (final t in rows) TaskTile(task: t, manager: _app.tasks, previews: _app.previews),
              ],
            ),
          );
        },
      ),
    ];
  }

  Widget _toolsSection(BuildContext context) {
    final platform = _engine.platform;
    return ExpansionTile(
      title: const Text('Tools and engines'),
      subtitle: Text('${_engines.where((e) => e.available).length} of ${_engines.length} engines available'),
      children: [
        ListTile(
          dense: true,
          title: Text(
            'Platform: ${platform.os}/${platform.arch}, ${platform.cpuCount} CPUs, '
            'process spawn: ${platform.supportsProcessSpawn}',
          ),
          subtitle: Text('Formats: ${_engine.formats.length}. Previews for: ${_engine.thumbnailFormats.join(', ')}'),
          trailing: TextButton(onPressed: _rescanTools, child: const Text('Re-scan tools')),
        ),
        for (final e in _engines)
          ListTile(
            dense: true,
            leading: Icon(e.available ? Icons.check_circle : Icons.error_outline),
            title: Text('${e.name} (${e.kind})'),
            subtitle: Text(e.available
                ? '${e.capabilities.length} conversions'
                    '${e.operations.isEmpty ? '' : ', operations: ${e.operations.map((o) => o.name).toSet().join(', ')}'}'
                : 'unavailable: ${e.unavailableReason}'),
          ),
      ],
    );
  }
}
