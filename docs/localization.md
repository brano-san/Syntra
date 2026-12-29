# Localizing Syntra

Syntra ships English and Russian. Those are also the complete locales in the reviewed Aster source (`crates/aster-core/src/i18n.rs`). A new profile uses English, including during startup. The System option chooses Russian on a Russian system and English elsewhere. Loading a profile preserves explicit English, Russian and System settings. A missing or unrecognized language value in JSON falls back to English without resetting other preferences. No database migration or history rewrite is required.

## Editing text

Use the `catalogue!` in [strings.rs](../crates/syntra-ui/src/strings.rs) for reusable interface labels. Supply English and Russian together. Use `Lang::with_count` for the `{count}` placeholder. Choose the correct noun with `Lang::plural` or use `Lang::count` for agent and task counts. Use `Lang::decimal`, `Lang::date` and `Lang::clock` for display values. Pass a local timestamp to the calendar functions after applying the UTC offset once.

Single-use text also appears in paired `ui.say` calls and inline branches in dialogs, menus, tooltips and notification templates. Keep accessible names and tooltip text separate. Translate only Syntra-owned text. Preserve user input, provider output, saved conversation content, file paths and protocol identifiers.

Errors crossing a crate boundary can use [`phrase!`](../crates/syntra-core/src/phrase.rs) with English first. The UI or runtime resolves the pair for display. Keep the existing encoded format readable so stored errors still work. Insert external values outside the translation pair.

## Adding a language

1. Add a stable serialized variant to `Language` in [records.rs](../crates/syntra-core/src/records.rs). Keep existing variant names and ordering compatible. Add the language's own name to the catalog.
2. Before enabling a third language, extend the current two-language selector in `Lang`, `Language::russian` and the platform locale probes to carry the resolved language. Update runtime, shell, notifications and inline selectors together. Keep English as the fallback.
3. Extend the catalog macro, placeholder checks, plural rules, number formatting and calendar formatting. Translate the catalog and every paired or inline interface string, including diagnostics intended for users. Review command names and provider-specific terminology.
4. After the translation is complete, register it in `Language::OPTIONS` and `Lang::language_name`. The Settings picker uses that registry for both displaying and storing the selection.

## Verification

```powershell
cargo test -j 4 -p syntra-core --lib phrase::tests
cargo test -j 4 -p syntra-ui --lib strings::tests
cargo test -j 4 -p syntra-ui --lib
```

The catalog test checks every key for empty entries and mismatched placeholders. The source check catches common direct string literals in menu items, labels, alerts and accessibility names. It is a targeted check. Review multiline calls, dynamically built messages, inline language branches and non-UI crates separately.

Use a temporary profile for manual checks. Verify the default language on a Russian system, switch between explicit languages and System, then restart. Check long labels at 100%, 125%, 150% and 200% Windows scale, with a narrow split pane and increased text size. Verify readable dialog actions, focus indicators, tooltips, keyboard navigation and a notification with its preview disabled.
