import 'package:drift/drift.dart';

/// A group of tasks started together (e.g. "convert these 40 photos").
@DataClassName('ConversionBatch')
class ConversionBatches extends Table {
  TextColumn get id => text()();
  TextColumn get label => text().nullable()();

  /// Cancel the remaining tasks as soon as one task fails for good.
  BoolColumn get failFast => boolean().withDefault(const Constant(false))();
  DateTimeColumn get createdAt => dateTime().withDefault(currentDateAndTime)();

  @override
  Set<Column> get primaryKey => {id};
}
