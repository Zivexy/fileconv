import 'dart:convert';
import 'dart:math';

import 'package:converter_bridge/converter_bridge.dart';
import 'package:converter_storage/converter_storage.dart';

/// Everything needed to (re)create a conversion request. Persisted in the task
/// row (`optionsJson`), so queued tasks survive an app restart.
class TaskSpec {
  const TaskSpec({
    required this.inputPath,
    required this.outputPath,
    required this.targetFormat,
    this.sourceFormat,
    this.options = const {},
    this.planner = const PlannerOptions(),
    this.overwrite = false,
    this.priority = 0,
  });

  final String inputPath;
  final String outputPath;

  /// Format id, extension or MIME type.
  final String targetFormat;
  final String? sourceFormat;

  /// Engine options (`quality`, `audio_bitrate`, ...). For same-format operations
  /// set `operation` here (e.g. `rotate`) and use the source format as target.
  final Map<String, String> options;
  final PlannerOptions planner;
  final bool overwrite;
  final int priority;

  String get optionsJson => jsonEncode({
        'options': options,
        'overwrite': overwrite,
        'planner': {
          'maxSteps': planner.maxSteps,
          'allowLossy': planner.allowLossy,
          'preferredEngine': planner.preferredEngine,
          'excludedEngines': planner.excludedEngines,
        },
      });

  factory TaskSpec.fromRow(ConversionTask row) {
    Map<String, dynamic> stored = {};
    try {
      final decoded = jsonDecode(row.optionsJson);
      if (decoded is Map<String, dynamic>) stored = decoded;
    } catch (_) {
      // old / corrupt row: fall back to defaults
    }
    final planner = stored['planner'];
    final plannerMap = planner is Map ? planner : const {};
    return TaskSpec(
      inputPath: row.inputPath,
      outputPath: row.outputPath,
      targetFormat: row.targetFormat,
      sourceFormat: row.sourceFormat,
      options: {
        for (final e in ((stored['options'] as Map?) ?? const {}).entries)
          '${e.key}': '${e.value}',
      },
      overwrite: stored['overwrite'] == true,
      priority: row.priority,
      planner: PlannerOptions(
        maxSteps: (plannerMap['maxSteps'] as num?)?.toInt() ?? 3,
        allowLossy: plannerMap['allowLossy'] as bool? ?? true,
        preferredEngine: plannerMap['preferredEngine'] as String?,
        excludedEngines: [
          for (final e in (plannerMap['excludedEngines'] as List?) ?? const [])
            '$e',
        ],
      ),
    );
  }

  TaskSpec copyWith({PlannerOptions? planner, String? sourceFormat}) => TaskSpec(
        inputPath: inputPath,
        outputPath: outputPath,
        targetFormat: targetFormat,
        sourceFormat: sourceFormat ?? this.sourceFormat,
        options: options,
        planner: planner ?? this.planner,
        overwrite: overwrite,
        priority: priority,
      );

  ConversionRequest toRequest(String id) => ConversionRequest(
        id: id,
        inputPath: inputPath,
        outputPath: outputPath,
        targetFormat: targetFormat,
        sourceFormat: sourceFormat,
        options: options,
        planner: planner,
        overwrite: overwrite,
      );
}

/// How failed tasks are retried.
class RetryPolicy {
  const RetryPolicy({
    this.maxAttempts = 3,
    this.baseDelay = const Duration(seconds: 2),
    this.backoffFactor = 2.0,
    this.maxDelay = const Duration(minutes: 1),
    this.retryableCodes = const {'io', 'platform', 'engine_failed', 'internal'},
    this.tryAlternativeEngine = true,
  });

  /// Total attempts including the first one.
  final int maxAttempts;
  final Duration baseDelay;
  final double backoffFactor;
  final Duration maxDelay;

  /// Error codes that may succeed when repeated. Everything else (invalid
  /// request, no route, missing tool, ...) fails immediately.
  final Set<String> retryableCodes;

  /// After an `engine_failed`, retry on a route that avoids the failed engine
  /// (only if the planner still finds one).
  final bool tryAlternativeEngine;

  bool isRetryable(String? code) => code != null && retryableCodes.contains(code);

  /// Delay before the next attempt, given how many attempts were already made.
  Duration delayFor(int attemptsDone) {
    final ms = baseDelay.inMilliseconds * pow(backoffFactor, max(0, attemptsDone - 1));
    return Duration(milliseconds: min(ms.round(), maxDelay.inMilliseconds));
  }
}
