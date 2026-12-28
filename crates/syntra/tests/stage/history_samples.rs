use syntra_core::event::AcpAgent;

pub const SAMPLES: [(AcpAgent, &str, &str); 3] = [
    (
        AcpAgent::Qwen,
        "projects/-work/chats/12345678-1000-4000-8000-000000000001.jsonl",
        r#"{"type":"user","uuid":"12345678-1000-4000-8000-000000000002","sessionId":"12345678-1000-4000-8000-000000000001","cwd":"/work/Мой проект","timestamp":"2026-01-01T10:00:00.123Z","message":{"role":"user","parts":[{"text":"Qwen example"}]}}
{"type":"assistant","uuid":"12345678-1000-4000-8000-000000000003","sessionId":"12345678-1000-4000-8000-000000000001","message":{"role":"model","parts":[{"text":"Qwen answer"}]}}"#,
    ),
    (
        AcpAgent::Kimi,
        "sessions/demo/session_123/agents/main/wire.jsonl",
        r#"{"type":"metadata","protocol_version":"1.5","created_at":1767261600123}
{"type":"config.update","cwd":"/work/Мой проект","systemPrompt":"not copied"}
{"type":"agent.message.appended","message":{"role":"user","content":[{"type":"text","text":"Kimi example"}]}}
{"type":"agent.message.appended","message":{"role":"assistant","content":[{"type":"text","text":"Kimi answer"}]}}"#,
    ),
    (
        AcpAgent::Vibe,
        "logs/session/session_20260101_100000_1234abcd/messages.jsonl",
        r#"{"role":"user","content":"Vibe example"}
{"role":"assistant","content":"Vibe answer"}"#,
    ),
];
