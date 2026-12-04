import 'dart:io';

import 'package:converter_tasks/converter_tasks.dart';
import 'package:flutter/foundation.dart';

enum ConverterMode { convert, compress }

typedef DetectFormat = Future<String> Function(String path);

/// Formats `format` can be converted to.
typedef ReachableTargets = Future<List<String>> Function(String format);

class StartRequest {
  const StartRequest({
    required this.inputs,
    required this.mode,
    required this.target,
    required this.preset,
    required this.keepMetadata,
    required this.outputDir,
  });

  final List<String> inputs;
  final ConverterMode mode;

  /// Target format for [ConverterMode.convert].
  final String? target;

  /// Quality preset id, empty = none.
  final String preset;
  final bool keepMetadata;

  /// `null` = next to each original file.
  final String? outputDir;
}

class StartOutcome {
  const StartOutcome({required this.batchId, required this.queued, this.rejected = const []});

  final String batchId;
  final int queued;
  final List<RejectedInput> rejected;
}

typedef Starter = Future<StartOutcome> Function(StartRequest request);

class SelectedFile {
  SelectedFile(this.path);

  final String path;
  String? format;
  bool detecting = true;
  String? error;
  int sizeBytes = 0;
}

/// State and rules of the main "convert" screen: which files are selected, which
/// target formats they have in common, and whether the job can start.
/// Contains no Flutter widgets, so it is unit-tested without the Rust core.
class ConverterController extends ChangeNotifier {
  ConverterController({
    required DetectFormat detect,
    required ReachableTargets reachable,
    required Set<String> Function() compressibleFormats,
    required Starter start,
    required this.defaultOutputDir,
    this.saveNextToOriginal = true,
    this.onBatchStarted,
  })  : _detect = detect,
        _reachable = reachable,
        _compressible = compressibleFormats,
        _start = start,
        outputDir = defaultOutputDir;

  final DetectFormat _detect;
  final ReachableTargets _reachable;
  final Set<String> Function() _compressible;
  final Starter _start;
  final String defaultOutputDir;

  /// Called once a batch has been queued (e.g. to export its results afterwards).
  final void Function(String batchId)? onBatchStarted;

  final List<SelectedFile> _files = [];
  final Map<String, List<String>> _reach = {};

  ConverterMode mode = ConverterMode.convert;
  String? _target;
  String preset = '';
  bool keepMetadata = true;
  bool saveNextToOriginal;
  String outputDir;

  bool starting = false;
  String? batchId;
  String? message;

  // ------------------------------------------------------------------ state

  List<SelectedFile> get files => List.unmodifiable(_files);
  String? get target => _target;
  bool get hasBatch => batchId != null;

  /// Formats every selected file can be converted to (sorted).
  List<String> get targets {
    final formats = {for (final f in _files) if (f.format != null) f.format!};
    if (formats.isEmpty) return const [];
    Set<String>? common;
    for (final fmt in formats) {
      final reach = (_reach[fmt] ?? const <String>[]).toSet();
      common = common == null ? reach : common.intersection(reach);
    }
    return (common ?? <String>{}).toList()..sort();
  }

  bool isCompressible(SelectedFile f) => f.format != null && _compressible().contains(f.format);

  /// Why the job cannot start yet (empty = it can).
  List<String> get blockers {
    final out = <String>[];
    if (_files.isEmpty) return ['Add at least one file'];
    if (_files.any((f) => f.detecting)) out.add('Detecting formats...');
    final unknown = _files.where((f) => !f.detecting && f.format == null).length;
    if (unknown > 0) out.add('$unknown file(s) with unknown format: remove them');
    if (mode == ConverterMode.convert) {
      if (!_files.any((f) => f.detecting) && unknown == 0) {
        if (targets.isEmpty) {
          out.add('The selected files have no common target format; convert different types separately');
        } else if (_target == null) {
          out.add('Choose a target format');
        }
      }
    } else {
      final bad = _files.where((f) => f.format != null && !isCompressible(f)).length;
      if (bad > 0) out.add('$bad file(s) cannot be compressed with the installed tools: remove them');
    }
    if (!saveNextToOriginal && outputDir.trim().isEmpty) out.add('Choose an output folder');
    return out;
  }

  bool get canStart => !starting && !hasBatch && blockers.isEmpty;

  // ---------------------------------------------------------------- actions

  Future<void> addFiles(Iterable<String> paths) async {
    message = null;
    final added = <SelectedFile>[];
    for (final path in paths) {
      if (_files.any((f) => f.path == path) || !File(path).existsSync()) continue;
      final f = SelectedFile(path);
      try {
        f.sizeBytes = File(path).lengthSync();
      } on FileSystemException {
        // size is only informational
      }
      _files.add(f);
      added.add(f);
    }
    notifyListeners();
    await Future.wait(added.map(_detectOne));
    _revalidateTarget();
    notifyListeners();
  }

  Future<void> _detectOne(SelectedFile f) async {
    try {
      final format = await _detect(f.path);
      f.format = format;
      if (!_reach.containsKey(format)) {
        _reach[format] = await _reachable(format);
      }
    } catch (e) {
      f.error = '$e';
    } finally {
      f.detecting = false;
    }
  }

  /// Re-reads the reachable targets (after the user installed a tool).
  Future<void> refreshTargets() async {
    for (final format in _reach.keys.toList()) {
      _reach[format] = await _reachable(format);
    }
    _revalidateTarget();
    notifyListeners();
  }

  void removeFile(String path) {
    _files.removeWhere((f) => f.path == path);
    _revalidateTarget();
    notifyListeners();
  }

  void clearFiles() {
    _files.clear();
    _target = null;
    notifyListeners();
  }

  void setMode(ConverterMode value) {
    mode = value;
    notifyListeners();
  }

  void setTarget(String? value) {
    _target = value;
    notifyListeners();
  }

  void setPreset(String value) {
    preset = value;
    notifyListeners();
  }

  void setKeepMetadata(bool value) {
    keepMetadata = value;
    notifyListeners();
  }

  void setSaveNextToOriginal(bool value) {
    saveNextToOriginal = value;
    notifyListeners();
  }

  void setOutputDir(String value) {
    outputDir = value;
    notifyListeners();
  }

  void _revalidateTarget() {
    if (_target != null && !targets.contains(_target)) _target = null;
  }

  /// Queues the job. Progress is then tracked through [batchId].
  Future<void> start() async {
    if (!canStart) return;
    starting = true;
    message = null;
    notifyListeners();
    try {
      final outcome = await _start(StartRequest(
        inputs: [for (final f in _files) f.path],
        mode: mode,
        target: _target,
        preset: preset,
        keepMetadata: keepMetadata,
        outputDir: saveNextToOriginal ? null : outputDir,
      ));
      if (outcome.queued == 0) {
        message = 'Nothing was queued: '
            '${outcome.rejected.map((r) => '${r.path} (${r.code})').join('; ')}';
      } else {
        batchId = outcome.batchId;
        onBatchStarted?.call(outcome.batchId);
        if (outcome.rejected.isNotEmpty) {
          message = 'Skipped: ${outcome.rejected.map((r) => '${r.path} (${r.code})').join('; ')}';
        }
      }
    } catch (e) {
      message = 'Error: $e';
    } finally {
      starting = false;
      notifyListeners();
    }
  }

  /// Back to file selection (options are kept).
  void newConversion() {
    _files.clear();
    _target = null;
    batchId = null;
    message = null;
    notifyListeners();
  }
}
