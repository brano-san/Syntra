# Historical 1.19.6 report · OpenCode 1.19.6 telemetry and reconciliation

These observations predate the change to the 2.7.0 minimum. See the [current verification report](opencode-evidence/v2.7.0.md).

## What is measured

The [desktop context calculation for the release](https://github.com/anomalyco/opencode/blob/v1.19.6/packages/app/src/components/session/session-context-metrics.ts) uses the last assistant response with a positive token count. The [TUI sidebar](https://github.com/anomalyco/opencode/blob/v1.19.6/packages/tui/src/feature-plugins/sidebar/context.tsx) uses the same component sum. Syntra matches the desktop formula for the main session and takes capacity from the corresponding backend and model. This is the last measured occupancy. Unsubmitted text, later tool results and unsent instructions may change the next request.

| Source in the release | Use in Syntra | Evidence and limits |
| --- | --- | --- |
| GET /provider, provider.list | Read limit.context for connected providerID/modelID pairs. Require positive capacity. | Live with the isolated syntra/tiny backend. Do not borrow the window from a different model with the same name. |
| message.updated and GET /session/{id}/message, session.messages | Sum input, output, reasoning, cache.read and cache.write from the latest eligible matching assistant. Ignore unrelated parents, older samples, hidden reasoning content and child usage. | Live counters and deterministic tests. A summary invalidates the reading until subsequent measured work. |
| GET /api/session/{id}/context, v2.session.context | Experimental check only. The response schema contains a list of active v2 messages. | HTTP 200 with an empty data array for a populated legacy session in all three checks. There is no occupancy number in that response. Syntra does not query this operation in the legacy adapter. |
| message.part.updated with a compaction part, session.compacted, POST /session/{id}/summarize, session.summarize | Manual success emits one history boundary. Automatic compaction starts from the marked part and finishes at a matching boundary or recovered completed summary. | Live manual summary. Offline tests for automatic compaction, replay and delayed SSE. |
| Assistant tokens and cost | Count the latest reading per unique assistant once for the current turn. Keep the aggregate separate from the context reading. Convert reported cost to microdollars. | Live token counters with a zero-cost synthetic model. Nonzero costs, cache and reasoning counters covered by fixtures. The API amount does not establish a subscription charge. |
| session.status and GET /session/status, session.status | Surface the server retry attempt and relative delay when available. Syntra leaves the retry with the server. | Offline. The next retry time is not a quota reset time. |
| Terminal non-retryable APIError | Recognize explicit structured quota errors from supported error codes, with no reset time, account ID or resumable flag. | Offline. A bare HTTP 429 or a temporary retry cannot establish exhaustion. No automatic continuation without verified account identity and quota availability. |

Implementation lives in [the provider feed](../../crates/syntra-providers/src/opencode/feed.rs), [telemetry](../../crates/syntra-providers/src/opencode/feed/telemetry.rs) and [fixture tests](../../crates/syntra-providers/src/opencode/feed/tests.rs).

## Repeat the release checks

Use the isolated [Windows test setup](opencode-evidence/README.md) with the loopback fixture in [verify-opencode.cjs](../../scripts/verify-opencode.cjs). For direct protocol probes run the same synthetic backend with a disposable HOME and XDG directories, disable unrelated providers and plugins, and use an ephemeral authenticated loopback server. Do not use any existing profile. Subscribe to /global/event before creating the test session.

1. Check the version and selected provider. On Windows x64 the tested release reported context capacity 16384. Create a session with wildcard Ask and submit two distinct prompt IDs with the same harmless smoke-hello input. Wait for a completed assistant with the correct parent and an idle session after each prompt.
2. Read session.messages after each completion. Both measured replies had 11 input tokens, 2 output tokens, zero reasoning, zero cache and zero reported cost. The last measurement was 13 of 16384 after either prompt. Cumulative usage across these two calls was 26. Query v2.session.context independently after each reply and after compaction. Compare only response shape and length.
3. Submit one explicit session.summarize with the same providerID and modelID and auto set to false. The tested release returned true, issued one local summarization call and published a compaction part followed by session.compacted. The resulting assistant message had summary set to true.
4. In a separate session ask the local fixture for smoke-question. On question.asked send two concurrent authenticated requests for that one request ID with different choices, Plain and Rich. The observed result was one HTTP success with true, one 404, one question.replied event with the winning answers and one continuation after the tool result. This checks competing HTTP replies, not two complete desktop applications.
5. Shut down the disposable server and model. Run `cargo test --locked -p syntra-providers --lib opencode` to validate identity checks, snapshot replacement, competing responses, compaction, quota handling and child-session isolation.
