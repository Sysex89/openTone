# Open issues

Known problems and missing pieces, roughly by priority within each group. Remove an entry
when it is fixed; add new ones as they are found.

## Bugs

1. **The centre panel does not shrink below about 700 px.** The transport row (about
   700 px) and the track rows (about 660 px) neither wrap nor shrink, and the timeline
   takes the widest of them as its width rather than the panel's. In a window narrower
   than about 1500 px the right-hand part of all three lies under the inspector. The editor
   opens maximized, so this shows on screens narrower than that or in a smaller window.

## Housekeeping

2. **Dated dependencies:** cpal 0.16 (current 0.18) and rand 0.8 (0.10).
3. **Placeholders with no effect:** `LoadPriority` (stored and shown per bank, never acted
   on), `BankCategory`, `TriggerParameters` / `CueTrigger` / `TriggerCondition`,
   `GlobalSettings::master_volume` and `default_fade_time_ms`, `file_format::manifest` and
   `ExportOptions::deterministic_seed`.
