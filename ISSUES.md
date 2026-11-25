# Open issues

Known problems and missing pieces, roughly by priority within each group. Remove an entry
when it is fixed; add new ones as they are found.

## Missing features

1. **Engine parameters have no definition.** A parameter exists only as a name inside
   `ExternalParamCmp` rules: it has no default (unset reads as 0) or range, and the test
   values set in the editor's inspector are not saved with the project.
2. **Exports drop layer and element names.** A session loaded from an `.otex` file names
   them "Layer 0", "Element 0", and so on.

## Housekeeping

3. **Dated dependencies:** egui/eframe 0.32 (current 0.37), cpal 0.16 (0.18) and rand 0.8
   (0.10).
4. **Placeholders with no effect:** `LoadPriority` (stored and shown per bank, never acted
   on), `BankCategory`, `TriggerParameters` / `CueTrigger` / `TriggerCondition`,
   `GlobalSettings::master_volume` and `default_fade_time_ms`, `file_format::manifest` and
   `ExportOptions::deterministic_seed`.
