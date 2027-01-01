# In-app notifications

Each `App` window owns one `notification::Host`. The paths below are relative to `crates/syntra-ui/src` unless noted.

## Change one place

- [Host and typed data](../../crates/syntra-ui/src/app/notification.rs) own card identity, deduplication, visibility, placement, stacking, lifetime and motion. Keep the same identity while an operation progresses. An action must identify the operation the user saw.
- [Shared card](../../crates/syntra-ui/src/app/notification/card.rs) owns layout, text wrapping, icon and metadata slots, action controls, progress and accessible interaction. Change common dimensions, colours and timings in [`theme::NotificationTheme`](../../crates/syntra-ui/src/theme.rs). Use the same tokens in every state, including reduced motion.
- [Update template](../../crates/syntra-ui/src/app/update_notice.rs) maps product metadata and domain state to a card through `Template::card`. `App::update_cards` gathers the current updates. Change update wording, metadata selection and action policy here. Use the provider's metadata and capabilities to add a source. The renderer never needs a provider match.

For short feedback, call `self.inform`, `self.success`, `self.warn` or `self.error` with localised text. For an actionable or long-running event, supply a `Card` with an `Id`, `Source`, `Category`, `Level`, title, `Icon` and `Dismiss` policy. Supply body, `Metadata`, `Progress` and `Button` actions as needed. Include the card in the collection in [`App::draw_notifications`](../../crates/syntra-ui/src/app/notification/stack.rs) and handle actions in the owning service. Revalidate the source and current operation before dispatch. Check the existing gallery and both languages when extending a shared capability.

## Migration inventory

| Previous surface and producers | Shared destination and retained behaviour |
| --- | --- |
| `app.rs` single toast, `app/paint.rs::finish_frame` and `app/motion.rs::toast`. Input, attachments, project discovery, clipboard, menus, queues, chat actions, slash commands, file operations, imports, settings, diagnostics and tray failures | Typed transient feedback in the window host. Short and long messages previously lasted 6 and 10 seconds. |
| `app.rs::session_error` and the separate failure stack. `Update::Failure` from the runtime, shell, startup catalog recovery, backups and saving a copy | Shared error cards. Preserve session context, background chat titles and bounded duplicate handling. |
| `app/export.rs::export_notice`, `app/utility.rs` and `app/utility/copies.rs` previously sent progress, completion, cancellation and errors to the same error toast | Shared feedback for command progress, saved messages, working copies and failures. The result dialog and the exporter still own their work. |
| `app/paint.rs::copy_notice` and `copy_alpha`. Clipboard completion, transcript and resource links, workers, viewer and native commands | Short success feedback through the shared presentation path. Preserve the 1,420 ms feedback period. Announce a successful copy once. |
| `app/quota/reminders.rs::reset_notice` drew its own foreground overlay. Background reminders used `alert_reset` | Shared actionable reminder with a 12-second foreground lifetime. The scheduler owns deadlines, account validity and the 64-reminder budget. A check requires an explicit user action. A background reminder queued for native delivery is consumed once. If notifications are disabled, denied, unavailable or suppressed by quiet policy, keep it for the next foreground view. |
| `app/update_notice.rs::draw_update_notice` combined the Syntra updater and one CLI offer | Shared update template and host for Syntra and all providers, including minimum-version warnings, Local and WSL. Each installation keeps its own state. Settings remains the durable place to inspect an operation. |
| `app/preferences/updates.rs::update_countdown` wrote directly to the transient message slot | Shared update presentation. The updater owns the visible-window countdown, Escape cancellation, pending-work checks, saving and restart. Dismissing a card never authorises a restart or cancels an installation. |
| `app/actions.rs` window retention and background mode, `app/notifications.rs` session events and test delivery | One event per intended channel. Background and test requests use the native delivery service. Keep activation separate from executing an approval or update. |

## Platform and interaction boundaries

The [desktop inbox](../../crates/syntra-ui/src/app/notifications.rs) filters session revisions, event identity, visibility, mutes and preview preferences. It handles replies, questions, permission requests, failed delivery, connection loss, quota interruptions, completed background tasks and subagents. The inbox retains up to 512 event keys, 64 pending requests and 16 held activations. Replaying a transcript must not generate a new desktop notification.

The [desktop service](../../crates/syntra/src/notifications.rs) exchanges requests and responses with the shell on bounded channels. Windows uses WinRT toasts, Linux uses freedesktop notifications over D-Bus and macOS uses UserNotifications. Native alerts carry title, body, sound, quiet policy and an optional session destination. Activation returns to the live window. The OS controls rendering and delivery. Keep private details out of native previews. See [desktop notification policy](../design/notifications.md).

Unread marks, window attention, tooltips, transcript notices, the inline session continuation choice, validation beside the composer, shared-folder checks, permission and confirmation dialogs, inline progress and diagnostics in Settings, the statistics status line and the gallery's image error are part of their owning controls. They stay in context. The startup holding screen and fatal process dialogs can appear before a usable window exists. Accessibility roles such as `Alert` also describe these controls. For live cards announce meaningful state transitions and keep progress ticks out of the announced text.

## Verification

Run `cargo test --locked -p syntra-ui --lib` for lifecycle, routing, geometry, shared token and architecture checks. The Windows offscreen gallery uses only simulated updates. Set `SYNTRA_SHOTS` to an output directory and run `cargo test --locked -p syntra-ui --lib notification_gallery -- --ignored` to save the six PNGs. The fixtures include a provider with a long name and no icon. They do not download packages or restart the app.

Tab reaches notification buttons in the normal focus order. Over a dialog, statistics or the image gallery use F6 to enter the visible notification controls, then Tab or Shift+Tab. Enter and Space invoke an action. Escape dismisses a focused card or cancels an active restart countdown.
