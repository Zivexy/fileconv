import 'dart:async';
import 'dart:math';

import 'package:converter_bridge/converter_bridge.dart';
import 'package:converter_tasks/converter_tasks.dart';

typedef Behavior = Future<ConversionResult> Function(
  ConversionRequest request,
  int call,
  Future<void> cancelled,
  void Function(double fraction) progress,
);

ConversionResult okResult(ConversionRequest r) => ConversionResult(
      requestId: r.id,
      status: ConversionStatus.succeeded,
      outputPath: r.outputPath,
      sourceFormat: 'txt',
      steps: const [],
      durationMs: 1,
    );

ConversionResult failResult(ConversionRequest r, String code, {String? engine}) =>
    ConversionResult(
      requestId: r.id,
      status: ConversionStatus.failed,
      steps: const [],
      durationMs: 1,
      sourceFormat: 'txt',
      errorCode: code,
      errorMessage: 'boom ($code)',
      errorEngineId: engine,
    );

ConversionResult cancelledResult(ConversionRequest r) => ConversionResult(
      requestId: r.id,
      status: ConversionStatus.cancelled,
      steps: const [],
      durationMs: 1,
      errorCode: 'cancelled',
    );

/// In-memory stand-in for the Rust core.
class FakeGateway implements ConversionGateway {
  FakeGateway(this.behavior, {this.planSucceeds = true});

  final Behavior behavior;
  final bool planSucceeds;
  final Map<String, int> calls = {};
  final Map<String, Completer<void>> _cancels = {};
  final List<PlannerOptions> plannedWith = [];
  int _running = 0;
  int maxRunning = 0;

  @override
  Stream<ConversionEvent> convert(ConversionRequest request) {
    final call = calls.update(request.id, (v) => v + 1, ifAbsent: () => 1);
    final cancel = _cancels[request.id] = Completer<void>();
    final controller = StreamController<ConversionEvent>();
    _running++;
    maxRunning = max(maxRunning, _running);
    () async {
      try {
        final result = await behavior(
          request,
          call,
          cancel.future,
          (f) => controller.add(ConversionProgress(request.id, f, null)),
        );
        controller.add(ConversionCompleted(request.id, result));
      } finally {
        _running--;
        await controller.close();
      }
    }();
    return controller.stream;
  }

  @override
  bool cancel(String requestId) {
    final c = _cancels[requestId];
    if (c == null || c.isCompleted) return false;
    c.complete();
    return true;
  }

  @override
  Future<ConversionPlan> plan(String source, String target,
      {PlannerOptions options = const PlannerOptions()}) async {
    plannedWith.add(options);
    if (!planSucceeds) throw const ConverterException('no_route', 'no route');
    return ConversionPlan(
        source: source, target: target, steps: const [], totalCost: 0, json: '{}');
  }
}
