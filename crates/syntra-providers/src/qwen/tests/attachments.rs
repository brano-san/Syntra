use super::*;

fn file(path: &str, media: &str) -> Attachment {
    Attachment { source: TargetPath { target: Target::Local, path: path.into() }, media_type: media.into(), image: media.starts_with("image/") }
}

fn submit(a: &mut QwenAdapter, files: &[Attachment], model: Option<&str>) -> Outbox {
    a.stage_media(PROMPT.into(), files.iter().map(|file| (file.source.clone(), vec![1, 2, 3])).collect());
    cmd(a, AgentCommand::Send { message: PROMPT.into(), text: "caption".into(), attachments: files.to_vec(), settings: ProviderSettings { model: model.map(str::to_owned), ..Default::default() } })
}

fn media_chat() -> QwenAdapter {
    let mut a = opening(spec());
    let mut h = hello();
    h["session"]["models"]["availableModels"][0]["_meta"]["modalities"] = json!({"audio":true,"image":true,"video":true,"pdf":true});
    line(&mut a, h);
    a
}

#[test]
fn project_references_use_cli_paths_with_raw_spaces_and_unicode() {
    for (root, file_path, expected) in [(r"E:\work", r"E:\work\src\Тест файл.rs", "file://E:/work/src/Тест файл.rs"), ("/work", "/work/src/Тест файл.rs", "file:///work/src/Тест файл.rs")] {
        let mut a = ready();
        a.spec.cwd.path = root.into();
        let req = wire(&submit(&mut a, &[file(file_path, "text/plain")], None));
        assert_eq!(req["body"]["prompt"][1], json!({"type":"resource_link","name":"Тест файл.rs","mimeType":"text/plain","uri":expected}));
    }
    for path in ["/work-other/outside.rs", "/work/../outside.rs", "/unrelated.rs", "relative.rs"] {
        let mut a = ready();
        assert!(submit(&mut a, &[file(path, "text/plain")], None).lines.is_empty());
    }
}

#[test]
fn model_media_requires_exact_capabilities_and_validates_actual_switch() {
    for (path, mime) in [("/work/doc.pdf", "application/pdf"), ("/work/movie.mp4", "video/mp4"), ("/work/clip.wav", "audio/wav")] {
        assert!(submit(&mut ready(), &[file(path, mime)], None).lines.is_empty());
    }
    let mut a = opening(spec());
    let mut h = hello();
    h["session"]["models"]["availableModels"][1]["_meta"] = json!({"modalities":{"audio":true}});
    line(&mut a, h);
    let req = wire(&submit(&mut a, &[file("/work/clip.wav", "audio/wav")], Some("other")));
    assert_eq!(req["path"], "/model");
    let refresh = wire(&response(&mut a, &req, 200, json!({})));
    let mut changed = hello()["session"].clone();
    changed["models"]["currentModelId"] = json!("other");
    let out = response(&mut a, &refresh, 200, changed);
    assert!(out.lines.is_empty() && out.events.iter().any(|e| matches!(e.event, AgentEvent::TuningRejected { .. })));
}

#[test]
fn native_prompt_keeps_media_types_and_does_not_expose_local_blob_paths() {
    let mut a = media_chat();
    let files = [file("/work/a.png", "image/png"), file("/work/clip.wav", "audio/wav"), file("/work/doc.pdf", "application/pdf"), file("/work/video.mp4", "video/mp4")];
    let request = wire(&submit(&mut a, &files, Some("default")));
    assert_eq!(
        request["body"]["prompt"],
        json!([
            {"type":"text","text":"caption"},
            {"type":"image","data":"AQID","mimeType":"image/png"},
            {"type":"audio","data":"AQID","mimeType":"audio/wav"},
            {"type":"resource","resource":{"mimeType":"application/pdf","uri":"attachment:///doc.pdf","blob":"AQID"}},
            {"type":"resource","resource":{"mimeType":"video/mp4","uri":"attachment:///video.mp4","blob":"AQID"}}
        ])
    );
    let out = response(&mut a, &request, 202, json!({"promptId":PROMPT}));
    assert!(out.events.iter().any(|e| matches!(e.event, AgentEvent::TurnStarted { .. })));
    a.stage_media(ID.into(), files[..2].iter().map(|f| (f.source.clone(), vec![1, 2, 3])).collect());
    let req = wire(&cmd(&mut a, AgentCommand::Steer { turn: PROMPT.into(), message: ID.into(), text: "steer".into(), attachments: files[..2].to_vec() }));
    assert_eq!(req["path"], "/mid-turn-message");
    assert_eq!(
        req["body"]["content"],
        json!([
            {"type":"image","data":"AQID","mimeType":"image/png"},
            {"type":"resource","resource":{"uri":"attachment:///clip.wav","mimeType":"audio/wav","blob":"AQID"}}
        ])
    );
    let out = response(&mut a, &req, 200, json!({"accepted":true,"messageId":ID}));
    assert_eq!(wire(&out)["path"], "/mid-turn-messages/send-now");
}

#[test]
fn probe_reports_transport_while_session_validates_the_model() {
    let mut a = QwenAdapter::probe(C, S, spec());
    a.started(0, &mut Outbox::default());
    let mut h = hello();
    h["session"]["models"] = json!({"availableModels":[{"modelId":"local-test(openai)"}]});
    h["capabilities"]["features"].as_array_mut().unwrap().push(json!("session_attachments"));
    let out = line(&mut a, h);
    assert!(out.events.iter().any(|e| matches!(&e.event,AgentEvent::Ready(r) if r.capabilities.images)));
    let mut a = opening(spec());
    let mut h = hello();
    h["session"]["models"]["availableModels"][0]["_meta"]["modalities"] = json!({});
    h["capabilities"]["features"].as_array_mut().unwrap().push(json!("session_attachments"));
    let out = line(&mut a, h);
    assert!(out.events.iter().any(|e| matches!(&e.event,AgentEvent::Ready(r) if !r.capabilities.images)));
    assert!(submit(&mut a, &[file("/work/a.png", "image/png")], None).lines.is_empty());
}
