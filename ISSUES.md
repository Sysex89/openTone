# Open issues

Known problems and missing pieces, roughly by priority within each group. Remove an entry
when it is fixed; add new ones as they are found.

## Housekeeping

1. **Dated dependencies:** cpal 0.16 (current 0.18) and rand 0.8 (0.10).
2. **Placeholders with no effect:** `LoadPriority` (stored and shown per bank, never acted
   on), `BankCategory`, `TriggerParameters` / `CueTrigger` / `TriggerCondition`,
   `GlobalSettings::master_volume` and `default_fade_time_ms`, `file_format::manifest` and
   `ExportOptions::deterministic_seed`.
