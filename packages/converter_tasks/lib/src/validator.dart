import 'dart:io';

import 'package:path/path.dart' as p;

import 'task_spec.dart';

class TaskValidationException implements Exception {
  const TaskValidationException(this.code, this.message);
  final String code;
  final String message;

  @override
  String toString() => 'TaskValidationException($code): $message';
}

/// Cheap pre-flight checks so obvious mistakes fail at enqueue time instead of
/// inside a worker.
class TaskValidator {
  const TaskValidator();

  Future<void> validate(TaskSpec spec) async {
    if (spec.targetFormat.trim().isEmpty) {
      throw const TaskValidationException('invalid_request', 'Target format is empty');
    }
    final input = File(spec.inputPath);
    if (!await input.exists()) {
      throw TaskValidationException('input_missing', 'Input file not found: ${spec.inputPath}');
    }
    if (await input.length() == 0) {
      throw TaskValidationException('input_empty', 'Input file is empty: ${spec.inputPath}');
    }
    final output = File(spec.outputPath);
    if (p.equals(p.absolute(input.path), p.absolute(output.path))) {
      throw const TaskValidationException('invalid_request', 'Output path equals input path');
    }
    if (!spec.overwrite && await output.exists()) {
      throw TaskValidationException('output_exists', 'Output file already exists: ${spec.outputPath}');
    }
    try {
      await output.parent.create(recursive: true);
    } on FileSystemException catch (e) {
      throw TaskValidationException('output_unwritable', 'Cannot create ${output.parent.path}: ${e.message}');
    }
  }
}
