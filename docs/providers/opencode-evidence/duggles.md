# OpenCode with local Ollama inference · 2027-01-01

Syntra used OpenCode 1.19.6 and `ollama/Duggles/qwen4-35b-uncensored:256k`. The Windows desktop CLI 2.4.5 listed the model and answered a standalone request. The Syntra host rejected that release at its API version check. Testing used separate disposable profiles and the official 1.19.6 packages without changing the installed CLI.

Ollama 0.40.22 ran on Windows with cloud access disabled. The CUDA runner exited with 0xc0000409 during initialization. A temporary Vulkan process on the RTX 5080 worked with a q8_0 KV cache. Ollama reported 262,144 tokens of context. No test filled the window. No real account, login, credit or billing was used.

## Desktop and host

| Check | Windows x64 | Ubuntu 22.04 in WSL 2 |
| --- | --- | --- |
| OpenCode regression checks | 53 passed | 53 passed |
| Three sessions and server restart | 57.21 s, passed | 54.72 s, passed |
| Initial and restart readiness including subscription | 1.465 s and 1.544 s | 1.063 s and 1.275 s |
| Median idle server tree with three sessions | 331.0 MiB | 324.6 MiB |
| First successful offscreen desktop run with real inference | 69.47 s | 93.57 s |
| Repeat desktop run checking the exact edit label and answer | 59.88 s | Not repeated |

The 53 checks per platform cover 34 adapter, 12 host, five UI, one interrupted transcript and one SQLite migration and rollback case. They use deterministic inputs. The separate host test used the distributed binary. Idle samples exclude the renderer and Ollama. Each measurement used three five-second intervals after a ten-second warm-up.

The temporary desktop test adapted the steps in `crates/syntra/tests/opencode.rs` to natural-language requests and the local model. Both builds streamed text, denied a write without creating a file, reopened from the tray, displayed the [diff and queue](duggles-queue.png), allowed a separate write once and verified the exact file contents. Both answered a question, stopped during generation, resumed the same session, skipped a duplicate import and created an independent fork. See the [Russian Windows view](duggles-windows.png) and the [Linux view](duggles-linux.png) at 125% scaling.

Windows OpenCode used the local Ollama endpoint directly. Linux Syntra ran inside WSL with the Linux host and CLI as its local target. A temporary loopback relay forwarded streaming model requests through Windows curl to the same Ollama instance. Windows-to-WSL target selection was outside this run.

On Windows the file picker accepted a PNG. The adapter refused it on send because this model has no image input. [The draft and attachment survived](duggles-no-vision.png). The error lists several settings without identifying the specific unsupported input. The first test incorrectly expected a refusal at selection. A subsequent test closed to the tray during teardown. The corrected test exercised Send and explicit shutdown and passed in 24.10 s.

## Direct server probes with the local model

- Two sessions in one directory and a third in another Git project kept their pending requests separate. Stopping a write and another stream left the question open. Two concurrent answers produced one success and one HTTP 404. The model returned the winning choice.
- The server still listed a cancelled edit after the session became idle. The regression test for suppressing that stale control passed. A child created while disconnected appeared under the correct parent after reconnect.
- A client discarded the prompt response, disconnected the event stream during generation and submitted a different prompt. Each ID had a single assistant response. Repeated reads agreed on IDs and token counts. The first generation finished before the second began. Mid-turn steering remains unverified.
- A custom slash command completed once with a delayed event reader. Manual compaction produced a summary on the selected model. The first probe read a user summary field. The corrected probe selected the completed assistant summary and checked its model ID.

These are targeted OpenCode results. The [broader verification notes](README.md) describe the separate synthetic suite. This run does not establish account, quota, update handoff or externally managed server behavior.
