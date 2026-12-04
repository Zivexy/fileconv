import 'package:material_ui/material_ui.dart';

import 'bootstrap.dart';
import 'presentation/bootstrap_error_page.dart';
import 'presentation/home_page.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  try {
    final container = await bootstrap();
    runApp(ConverterApp(container: container));
  } catch (error, stack) {
    runApp(BootstrapErrorApp(error: error, stackTrace: stack));
  }
}

class ConverterApp extends StatelessWidget {
  const ConverterApp({super.key, required this.container});

  final AppContainer container;

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'File Converter',
      debugShowCheckedModeBanner: false,
      theme: ThemeData(colorSchemeSeed: Colors.indigo, useMaterial3: true),
      darkTheme: ThemeData(
        colorSchemeSeed: Colors.indigo,
        brightness: Brightness.dark,
        useMaterial3: true,
      ),
      home: HomePage(container: container),
    );
  }
}
