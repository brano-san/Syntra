# Syntra project overview

[OpenCode](providers/opencode.md) requires stable CLI 2.7.0 or later and uses an authenticated local server. See the [release contract](providers/opencode-server.md) for version requirements and the migration path from ACP.

[Qwen Code](providers/qwen.md) uses the official CLI's authenticated local HTTP and SSE interfaces. The compatibility matrix covers setup, recovery and migration from the earlier ACP adapter.

[Kimi Code](providers/kimi.md) uses the official CLI over ACP with the user's Kimi account. One process serves every Kimi chat in an environment. See the document for payment sources, known CLI gaps and what remains unverified.

[ZCode (GLM)](providers/zcode.md) is an opt-in native app-server integration in Preview. It needs a Z.ai account sign-in in Syntra or an API-key provider in ZCode's own configuration. See the compatibility matrix for setup, tested versions and remaining gaps.

[Русская версия](PROJECT.ru.md)

Syntra lets developers keep several CLI agents open in one native window. A project can have multiple workspaces. Each session is bound to a specific local or WSL environment. Tabs are views into sessions. Closing a tab leaves the session and its history intact. By default, closing the window keeps active work running in the background.

## Main workflows

- Arrange independent tab stacks in split panes. Keep the reading position in one chat while another streams.
- Review agent activity in the transcript. Open individual child conversations read-only, answer pending questions and handle approval requests.
- Check provider availability, choose per-project models and manage CLI profiles by environment. Experimental ACP providers require explicit setup.
- Inspect quotas, background work and Git changes without leaving the workspace. Choose whether an interrupted chat continues after a usage limit resets.
- Search long conversations and import local history. The renderer loads transcript content on demand.

## Engineering references

| Guide | Purpose |
| --- | --- |
| [Contributor guide](../AGENTS.md) | Build, test and coding conventions |
| [Architecture](architecture/architecture.md) | Crate boundaries and runtime contracts |
| [Background work](background-work.md) | Window lifecycle, activation and shutdown |
| [UI](architecture/ui.md) | Layout, states and controls |
| [Design reviews](architecture/reviews.md) | Prior feedback and decisions |
| [Status](STATUS.md) | Live, simulated and pending verification |
| [Roadmap](ROADMAP.md) | Planned work |
| [Decisions](DECISIONS.md) | Engineering tradeoffs and dependencies |
| [Known issues](KNOWN_ISSUES.md) | Current limitations |
| [Performance](PERFORMANCE.md) | Benchmarks and memory measurements |
| [Provider matrix](providers/agent-matrix.md) | Integration types and capabilities |
| [Product comparison](research/feature-matrix.md) | Research |
| [Localization](localization.md) | Language registration and translation checks |

Historical design and release documents retain their original language.
