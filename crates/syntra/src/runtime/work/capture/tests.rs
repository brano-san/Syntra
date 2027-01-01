#![allow(clippy::unwrap_used)]
use super::*;
use crate::{
    desktop::{Ask, Desktop, SaveSource},
    hosts::Hosts,
    library::Shelf,
};
use std::fs;
use syntra_core::{
    ids::WorkspaceId,
    records::{Project, Workspace},
};
use syntra_gfx::shell::Waker;
use syntra_store::Store;
use syntra_host::proto::{FromHost, HostError, RequestId, ToHost};
use syntra_core::transcript::Block;
use std::ops::Range;

struct Wake;
impl Waker for Wake {
    fn wake(&self) {}
}

const SESSION: SessionId = SessionId(12);

struct TestPort {
    desktop: Desktop,
    host: Sender<ToHost>,
    replies: Receiver<FromHost>,
}

impl WorkPort for TestPort {
    fn image_store(&self) -> Result<Arc<Store>> {
        self.desktop.image_store()
    }

    fn request(&self, target: &Target, request: Request, cancel: &Cancellation) -> Result<Reply> {
        cancel.check()?;
        assert!(target.is_local());
        self.host.send(ToHost::Request { id: RequestId(1), request }).unwrap();
        let FromHost::Reply { result, .. } = self.replies.recv_timeout(Duration::from_secs(5)).unwrap() else { unreachable!() };
        result.map_err(Error::Host)
    }

    fn save_original(&self, bytes: Vec<u8>, extension: &'static str) -> Result<()> {
        self.desktop.save_original(bytes, extension)
    }

    fn read(&self, _: Effect, _: &Cancellation) -> Result<Update> {
        unreachable!()
    }
    fn upload(&self, _: &TargetPath, _: &str, _: Vec<u8>, _: &Cancellation) -> Result<TargetPath> {
        unreachable!()
    }
    fn page(&self, _: SessionId, _: &Scope, _: Range<u32>, _: &Cancellation) -> Result<Vec<Arc<Block>>> {
        unreachable!()
    }
    fn resource(&self, _: TargetPath, _: OpenAction, _: Option<u32>, _: Option<DecodedImage>, _: &Cancellation) -> Result<()> {
        unreachable!()
    }
    fn open_url(&self, _: &str, _: &Cancellation) -> Result<()> {
        unreachable!()
    }
    fn copy_text(&self) -> CopyText {
        unreachable!()
    }
}

fn desktop(store: &Arc<Store>) -> (TestPort, Receiver<Ask>) {
    let (asks, rx) = bounded(1);
    let desk = Desktop { hosts: Hosts::new(bounded(1).0), shelf: Shelf::new(store), asks, waker: Arc::new(Wake), attachments: Default::default(), store: Arc::downgrade(store) };
    let (host, incoming) = bounded(1);
    let (outgoing, replies) = bounded(1);
    thread::spawn(move || {
        let _ = syntra_host::server::serve_channels(incoming, outgoing);
    });
    assert!(matches!(replies.recv_timeout(Duration::from_secs(5)), Ok(FromHost::Welcome { .. })));
    (TestPort { desktop: desk, host, replies }, rx)
}

fn session(store: &Store, root: TargetPath, target_id: SessionId, sources: Vec<ImageSource>) {
    let project = ProjectId(target_id.0 + 1);
    let workspace = WorkspaceId(target_id.0 + 2);
    store.create_project(Project { id: project, name: "Pictures".into(), workspaces: vec![Workspace { id: workspace, root: root.clone() }], icon_revision: 0, has_icon: false, collapsed: false, archived: false, order: 1 }).unwrap().wait().unwrap();
    let meta = SessionMeta {
        history: Default::default(),
        id: target_id,
        project,
        workspace,
        root,
        facts: None,
        provider: ProviderKind::Codex,
        external_id: None,
        title: "Images".into(),
        titled_by_user: false,
        settings: Default::default(),
        pinned: false,
        archived: false,
        created_ms: 0,
        active_ms: 0,
    };
    store.create_session(meta).unwrap().wait().unwrap();
    let connection = ConnectionId(41);
    let mut state = SessionState::new(target_id, Resume::default());
    state.connecting(connection);
    for (i, image) in sources.into_iter().enumerate() {
        let event = AgentEvent::ImageViewed { key: format!("event/{i}").into(), image, alt: String::new(), operation: None };
        assert!(state.apply(SessionEvent { session: target_id, scope: Scope::Foreground, connection, at_ms: unix_ms(), event }));
    }
    store.commit_buffered(vec![state.take_batch().unwrap()]).unwrap().wait().unwrap();
}

fn original() -> Vec<u8> {
    let mut data = Vec::new();
    png::Encoder::new(&mut data, 1000, 1).write_header().unwrap().write_image_data(&[70; 1000]).unwrap();
    data
}

#[test]
fn captured_images_survive_file_changes_deletion_restart_and_save_the_exact_original() {
    let tmp = std::env::temp_dir().join(NativeId::unique().as_str());
    fs::create_dir(&tmp).unwrap();
    let original = original();
    let input = tmp.join("image.png");
    fs::write(&input, &original).unwrap();
    let file = tmp.join("history.sqlite");
    let store = Arc::new(Store::open(&file).unwrap());
    let root = TargetPath { target: Target::Local, path: tmp.to_str().unwrap().into() };
    let key = NativeId::unique();
    let manual = NativeId::unique();
    let reference = |key| ImageSource::Stored { session: SESSION, key, path: Some("image.png".into()) };
    let retry = NativeId::unique();
    let absent = ImageSource::Stored { session: SESSION, key: manual.clone(), path: Some("absent.png".into()) };
    session(&store, root.clone(), SESSION, vec![reference(key.clone()), absent, ImageSource::Path("image.png".into()), reference(retry.clone())]);
    let (desk, _) = desktop(&store);
    let c = Cancellation::default();
    let job = Capture { id: 1, session: SESSION, key: key.clone(), root, provider: ProviderKind::Codex, login: None, external: None, at_ms: unix_ms(), source: ImageSource::Path("image.png".into()), cancel: c.clone() };
    let result = job.execute(&desk);
    let Some(Update::ImageStored { error, .. }) = result.result.unwrap().update else { unreachable!() };
    assert_eq!(error, None);
    let blocks = store.blocks(SESSION, Scope::Foreground, 0..1).unwrap().wait().unwrap();
    let Body::Work(group) = &blocks.blocks[0].body else { unreachable!() };
    let ImageSource::Stored { key: old, .. } = &group.images[2].image else { unreachable!() };
    let small = decode(&desk, SESSION, old, 320, &c).unwrap();
    assert_eq!((small.width, small.original), (320, (1000, 1)));
    store.save_image(SESSION, retry.clone(), Err("busy".into())).unwrap().wait().unwrap();
    assert_eq!(decode(&desk, SESSION, &retry, 480, &c).unwrap().original, (1000, 1));
    store.save_image(SESSION, manual.clone(), Err("missing".into())).unwrap().wait().unwrap();
    assert!(decode(&desk, SESSION, &manual, 480, &c).is_err());
    locate(&desk, SESSION, &manual, &[], &input, &c).unwrap();
    assert!(locate(&desk, SESSION, &manual, &[], &input, &c).is_err());
    fs::write(&input, b"new version").unwrap();
    assert_eq!(decode(&desk, SESSION, &key, 480, &c).unwrap().original, (1000, 1));
    fs::remove_file(&input).unwrap();
    drop(desk);
    drop(store);
    let store = Arc::new(Store::open(&file).unwrap());
    let (desk, asks) = desktop(&store);
    for k in [&key, &manual, old, &retry] {
        let full = decode(&desk, SESSION, k, u32::MAX, &c).unwrap();
        assert_eq!((full.width, full.height), (1000, 1));
        action(&desk, SESSION, k, OpenAction::Save, &c).unwrap();
        assert!(matches!(asks.recv().unwrap(),Ask::SaveAs {source:SaveSource::Image(bytes),name} if bytes==original && name=="image.png"));
    }
    drop(desk);
    drop(store);
    fs::remove_dir_all(&tmp).unwrap();
}

#[test]
fn captured_images_are_read_offline_for_wsl_and_cannot_be_restored_from_another_environment() {
    let tmp = std::env::temp_dir().join(NativeId::unique().as_str());
    fs::create_dir(&tmp).unwrap();
    let file = tmp.join("history.sqlite");
    let store = Arc::new(Store::open(&file).unwrap());
    let root = TargetPath { target: Target::wsl("guid", "Ubuntu", "user"), path: "/project".into() };
    let key = NativeId::unique();
    let missing = NativeId::unique();
    let reference = |key| ImageSource::Stored { session: SESSION, key, path: Some("/tmp/test.png".into()) };
    session(&store, root.clone(), SESSION, vec![reference(key.clone()), reference(missing.clone())]);
    let (desk, _) = desktop(&store);
    let c = Cancellation::default();
    let job = Capture { id: 1, session: SESSION, key: key.clone(), root, provider: ProviderKind::Claude, login: None, external: None, at_ms: unix_ms(), source: ImageSource::Encoded { media_type: "image/png".into(), bytes: original().into() }, cancel: c.clone() };
    job.save(&desk).unwrap();
    assert_eq!(decode(&desk, SESSION, &key, 32, &c).unwrap().width, 32);
    assert!(matches!(locate(&desk, SESSION, &missing, &[], &tmp.join("local.png"), &c), Err(Error::TargetMismatch)));
    assert!(prepare(Arc::from(&b"bad image"[..])).is_err());
    drop(desk);
    drop(store);
    fs::remove_dir_all(&tmp).unwrap();
}

#[test]
fn feedback08_local_file_url_decodes_existing_screenshot_only_when_present() {
    let tmp = std::env::temp_dir().join(NativeId::unique().as_str());
    fs::create_dir(&tmp).unwrap();
    let store = Arc::new(Store::open(tmp.join("history.sqlite")).unwrap());
    let (desk, _) = desktop(&store);
    let bytes = original();
    let path = tmp.join("Окно JEMU.png");
    let base = tmp.to_str().unwrap();
    let url = format!("file://{}{}", if cfg!(windows) { "/" } else { "" }, path.to_str().unwrap().replace('\\', "/").replace(' ', "%20"));
    let load = || super::super::image_bytes(&desk, &Target::Local, base, &url, 1 << 20, &Cancellation::default());
    let missing = || super::super::inline_image_error(load().err().unwrap()).to_string();
    assert!(missing().contains("not found"));
    fs::write(&path, &bytes).unwrap();
    assert_eq!(load().unwrap().0, bytes);
    let project = tmp.join("project");
    fs::create_dir(&project).unwrap();
    let decode = |root: &str, path: &str, side| super::super::decode_file(&desk, 97, Target::Local, root.into(), path.into(), side, &Cancellation::default()).unwrap();
    for link in [&url, &path.to_str().unwrap().replace('\\', "/"), "../Окно JEMU.png"] {
        let project = project.to_str().unwrap();
        let Update::FileImage { key: 97, file, .. } = decode(project, link, 640) else { panic!() };
        assert_eq!(file.base, project);
        assert_eq!(file.path, link);
        assert!(!super::super::image_changed(&desk, &file, &Cancellation::default()).unwrap());
        assert_eq!(super::super::image_bytes(&desk, &Target::Local, project, link, 1 << 20, &Cancellation::default()).unwrap().0, bytes);
        assert!(matches!(decode(project, link, u32::MAX), Update::Image { key: 97, image: Ok(_) }));
    }
    let root = TargetPath { target: Target::Local, path: base.into() };
    assert_eq!(read_source(&desk, &root, &url, None, i64::MAX, &Cancellation::default()).unwrap(), bytes);
    fs::remove_file(&path).unwrap();
    assert!(missing().contains("not found"));
    fs::write(&path, &bytes).unwrap();
    assert_eq!(load().unwrap().0, bytes);
    drop(desk);
    drop(store);
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn captures_from_a_separate_profile_name_that_profile() {
    let tmp = std::env::temp_dir().join(NativeId::unique().as_str());
    fs::create_dir(&tmp).unwrap();
    let store = Arc::new(Store::open(tmp.join("history.sqlite")).unwrap());
    let (desk, _) = desktop(&store);
    let (host, requests) = bounded(1);
    let (outgoing, replies) = bounded(1);
    let port = TestPort { host, replies, ..desk };
    let root = TargetPath { target: Target::Local, path: tmp.to_str().unwrap().into() };
    for login in [Some(42), None] {
        outgoing.send(FromHost::Reply { id: RequestId(1), result: Err(HostError { kind: HostErrorKind::PermissionDenied, message: "no".into() }) }).unwrap();
        let live = Live { provider: ProviderKind::Codex, session: Some("chat".into()), login };
        assert!(read_source(&port, &root, "image.png", Some(live), 7, &Cancellation::default()).is_err());
        let Ok(ToHost::Request { request, .. }) = requests.try_recv() else { unreachable!() };
        match login {
            Some(id) => assert!(matches!(request, Request::ReadProfileImage { login, live: (ProviderKind::Codex, Some(chat)), .. } if login == id && chat == "chat")),
            None => assert!(matches!(request, Request::ReadImage { live: Some((ProviderKind::Codex, Some(_))), .. })),
        }
    }
    drop(port);
    drop(store);
    fs::remove_dir_all(&tmp).unwrap();
}

#[test]
fn separate_profile_keeps_project_images_with_an_older_helper() {
    let tmp = std::env::temp_dir().join(NativeId::unique().as_str());
    fs::create_dir(&tmp).unwrap();
    let store = Arc::new(Store::open(tmp.join("history.sqlite")).unwrap());
    let (desk, _) = desktop(&store);
    let (host, requests) = bounded(4);
    let (outgoing, replies) = bounded(4);
    let port = TestPort { host, replies, ..desk };
    let root = TargetPath { target: Target::Local, path: tmp.to_str().unwrap().into() };
    let bytes = original();
    let stamp = syntra_host::proto::ImageStamp { id: [1, 2], size: bytes.len() as u64, modified_ns: 1 };
    let refused = |kind| Err(HostError { kind, message: "no".into() });
    for (second, readable) in [(Ok(Reply::ImageBytes { bytes: syntra_host::proto::Payload(bytes.clone()), stamp }), true), (refused(HostErrorKind::PermissionDenied), false), (refused(HostErrorKind::Unsupported), false)] {
        outgoing.send(FromHost::Reply { id: RequestId(1), result: refused(HostErrorKind::Unsupported) }).unwrap();
        outgoing.send(FromHost::Reply { id: RequestId(1), result: second }).unwrap();
        let live = Live { provider: ProviderKind::Codex, session: Some("chat".into()), login: Some(42) };
        let loaded = read_source(&port, &root, "image.png", Some(live), 7, &Cancellation::default());
        match loaded {
            Ok(loaded) => assert!(readable && loaded == bytes),
            Err(error) => assert!(!readable && error.to_string().contains("Update the helper"), "{error}"),
        }
        let sent: Vec<_> = requests.try_iter().filter_map(|frame| if let ToHost::Request { request, .. } = frame { Some(request) } else { None }).collect();
        assert!(matches!(&sent[..], [Request::ReadProfileImage { login: 42, .. }, Request::ReadImage { live: Some((ProviderKind::Codex, None)), .. }]), "{sent:?}");
    }
    drop(port);
    drop(store);
    fs::remove_dir_all(&tmp).unwrap();
}
