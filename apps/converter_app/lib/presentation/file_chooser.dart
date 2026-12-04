import 'package:file_picker/file_picker.dart';

/// The only place that talks to the `file_picker` plugin, so the rest of the app
/// (and its tests) do not depend on it.
///
/// Linux needs `zenity` or `kdialog` installed for the dialogs.
abstract interface class FileChooser {
  /// Opens the system dialog; returns the chosen paths (empty if cancelled).
  Future<List<String>> pickFiles();

  /// Opens a folder dialog; `null` if cancelled.
  Future<String?> pickDirectory();
}

class SystemFileChooser implements FileChooser {
  const SystemFileChooser();

  @override
  Future<List<String>> pickFiles() async {
    final result = await FilePicker.platform.pickFiles(
      allowMultiple: true,
      dialogTitle: 'Choose files to convert',
    );
    if (result == null) return const [];
    return [
      for (final f in result.files)
        if (f.path != null) f.path!,
    ];
  }

  @override
  Future<String?> pickDirectory() =>
      FilePicker.platform.getDirectoryPath(dialogTitle: 'Choose the output folder');
}
