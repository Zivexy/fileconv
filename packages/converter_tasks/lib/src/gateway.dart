import 'package:converter_bridge/converter_bridge.dart';

/// What the task layer needs from the conversion core. Implemented by
/// [EngineGateway] in the app and by fakes in tests.
abstract interface class ConversionGateway {
  /// Emits progress events and ends with one `ConversionCompleted`.
  Stream<ConversionEvent> convert(ConversionRequest request);

  /// `true` if the request was running and cancellation was signalled.
  bool cancel(String requestId);

  Future<ConversionPlan> plan(
    String source,
    String target, {
    PlannerOptions options,
  });
}

class EngineGateway implements ConversionGateway {
  const EngineGateway(this._engine);
  final ConverterEngine _engine;

  @override
  Stream<ConversionEvent> convert(ConversionRequest request) =>
      _engine.convert(request);

  @override
  bool cancel(String requestId) => _engine.cancel(requestId);

  @override
  Future<ConversionPlan> plan(
    String source,
    String target, {
    PlannerOptions options = const PlannerOptions(),
  }) =>
      _engine.plan(source, target, options: options);
}
