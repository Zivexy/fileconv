/// Dart domain models of the conversion core. They deliberately do not expose the
/// generated flutter_rust_bridge DTOs, so the rest of the app stays independent
/// of the bridge.
library;

class FormatInfo {
  const FormatInfo({
    required this.id,
    required this.name,
    required this.category,
    required this.extensions,
    required this.mimeTypes,
  });

  final String id;
  final String name;
  final String category;
  final List<String> extensions;
  final List<String> mimeTypes;
}

enum Confidence { low, medium, high }

class DetectionResult {
  const DetectionResult({
    required this.format,
    required this.confidence,
    required this.method,
    this.mimeType,
  });

  final String format;
  final Confidence confidence;
  final String method;
  final String? mimeType;
}

class Capability {
  const Capability({
    required this.from,
    required this.to,
    required this.cost,
    required this.lossy,
  });

  final String from;
  final String to;
  final int cost;
  final bool lossy;
}

/// A same-format operation, e.g. PDF `rotate` / `merge` (request it with
/// `options['operation'] = name` and `targetFormat == sourceFormat`).
class Operation {
  const Operation({
    required this.format,
    required this.name,
    required this.description,
    required this.cost,
  });

  final String format;
  final String name;
  final String description;
  final int cost;
}

class EngineInfo {
  const EngineInfo({
    required this.id,
    required this.name,
    required this.kind,
    required this.available,
    required this.capabilities,
    this.operations = const [],
    this.version,
    this.unavailableReason,
  });

  final String id;
  final String name;
  final String? version;
  final String kind;
  final bool available;
  final String? unavailableReason;
  final List<Capability> capabilities;
  final List<Operation> operations;
}

class PlannerOptions {
  const PlannerOptions({
    this.maxSteps = 3,
    this.allowLossy = true,
    this.preferredEngine,
    this.excludedEngines = const [],
  });

  final int maxSteps;
  final bool allowLossy;
  final String? preferredEngine;
  final List<String> excludedEngines;

  PlannerOptions copyWith({
    int? maxSteps,
    bool? allowLossy,
    String? preferredEngine,
    List<String>? excludedEngines,
  }) =>
      PlannerOptions(
        maxSteps: maxSteps ?? this.maxSteps,
        allowLossy: allowLossy ?? this.allowLossy,
        preferredEngine: preferredEngine ?? this.preferredEngine,
        excludedEngines: excludedEngines ?? this.excludedEngines,
      );
}

class PlanStep {
  const PlanStep({
    required this.engineId,
    required this.from,
    required this.to,
    required this.cost,
    required this.lossy,
  });

  final String engineId;
  final String from;
  final String to;
  final int cost;
  final bool lossy;
}

class ConversionPlan {
  const ConversionPlan({
    required this.source,
    required this.target,
    required this.steps,
    required this.totalCost,
    required this.json,
  });

  final String source;
  final String target;
  final List<PlanStep> steps;
  final int totalCost;

  /// Serialized form, suitable for the `planJson` column.
  final String json;

  bool get isDirect => steps.length == 1;
}

class ConversionRequest {
  const ConversionRequest({
    required this.id,
    required this.inputPath,
    required this.outputPath,
    required this.targetFormat,
    this.sourceFormat,
    this.options = const {},
    this.planner = const PlannerOptions(),
    this.overwrite = false,
  });

  /// Use the task id from the database.
  final String id;
  final String inputPath;
  final String outputPath;

  /// Format id, extension or MIME type. `null` = auto-detect.
  final String? sourceFormat;
  final String targetFormat;
  final Map<String, String> options;
  final PlannerOptions planner;
  final bool overwrite;
}

enum ConversionStatus { succeeded, failed, cancelled }

class StepResult {
  const StepResult({
    required this.engineId,
    required this.from,
    required this.to,
    required this.durationMs,
    required this.warnings,
  });

  final String engineId;
  final String from;
  final String to;
  final int durationMs;
  final List<String> warnings;
}

class ConversionResult {
  const ConversionResult({
    required this.requestId,
    required this.status,
    required this.steps,
    required this.durationMs,
    this.outputPath,
    this.sourceFormat,
    this.plan,
    this.errorCode,
    this.errorMessage,
    this.errorEngineId,
  });

  final String requestId;
  final ConversionStatus status;
  final String? outputPath;
  final String? sourceFormat;
  final ConversionPlan? plan;
  final List<StepResult> steps;
  final int durationMs;
  final String? errorCode;
  final String? errorMessage;

  /// Engine that caused the failure (`null` if not engine-related).
  final String? errorEngineId;

  bool get isSuccess => status == ConversionStatus.succeeded;
}

/// Preview image written by the core.
class ThumbnailResult {
  const ThumbnailResult({required this.path, required this.engineId, required this.format});

  /// `.png` or `.jpg`, chosen by the core from the source format.
  final String path;
  final String engineId;

  /// Detected source format.
  final String format;
}

/// A named bundle of engine options for one format category. Select it with
/// `options['quality_preset'] = id`; explicit options still win.
class QualityPreset {
  const QualityPreset({
    required this.id,
    required this.name,
    required this.description,
    required this.category,
    required this.options,
  });

  final String id;
  final String name;
  final String description;

  /// `image`, `video`, `audio` or `document`.
  final String category;
  final Map<String, String> options;
}

/// Event of a running conversion.
sealed class ConversionEvent {
  const ConversionEvent(this.requestId);
  final String requestId;
}

class ConversionProgress extends ConversionEvent {
  const ConversionProgress(super.requestId, this.fraction, this.message);
  final double fraction;
  final String? message;
}

class ConversionCompleted extends ConversionEvent {
  const ConversionCompleted(super.requestId, this.result);
  final ConversionResult result;
}

class PlatformDescription {
  const PlatformDescription({
    required this.os,
    required this.arch,
    required this.supportsProcessSpawn,
    required this.cpuCount,
  });

  final String os;
  final String arch;
  final bool supportsProcessSpawn;
  final int cpuCount;
}

/// Error thrown by the engine facade (wraps the Rust-side `BridgeError`).
class ConverterException implements Exception {
  const ConverterException(this.code, this.message);
  final String code;
  final String message;

  @override
  String toString() => 'ConverterException($code): $message';
}
