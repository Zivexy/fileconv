import 'package:material_ui/material_ui.dart';

class BootstrapErrorApp extends StatelessWidget {
  const BootstrapErrorApp({super.key, required this.error, this.stackTrace});

  final Object error;
  final StackTrace? stackTrace;

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      home: Scaffold(
        appBar: AppBar(title: const Text('Startup failed')),
        body: SingleChildScrollView(
          padding: const EdgeInsets.all(16),
          child: SelectableText('$error\n\n${stackTrace ?? ''}'),
        ),
      ),
    );
  }
}
