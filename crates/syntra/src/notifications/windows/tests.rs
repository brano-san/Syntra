use super::*;
use syntra_core::ids::{ProjectId, SessionId};

fn alert(session: SessionId, project: ProjectId) -> Alert {
    Alert { destination: Some(Destination { session, project, block: None }), title: "Тест синхронизации · Syntra · Test".into(), body: "Проверка уведомлений".into(), sound: false, quiet: true }
}

#[test]
fn feedback29_windows_group_is_bound_to_session_without_replacing_other_events() -> windows_core::Result<()> {
    windows_core::init_mta()?;
    let first = prepare(&alert(SessionId(1), ProjectId(3)))?;
    let next = prepare(&alert(SessionId(1), ProjectId(3)))?;
    let second = prepare(&alert(SessionId(2), ProjectId(3)))?;
    assert_eq!(first.Group()?, next.Group()?);
    assert_ne!(first.Group()?, second.Group()?);
    assert_ne!(first.Tag()?, next.Tag()?);
    Ok(())
}

#[test]
#[ignore = "uses the registered Windows application identity with suppressed popups"]
fn feedback29_windows_history_returns_distinct_chats() -> windows_core::Result<()> {
    windows_core::init_mta()?;
    identity();
    let app = HSTRING::from(ID);
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&app)?;
    assert_eq!(notifier.Setting()?, NotificationSetting::Enabled);
    let history = ToastNotificationManager::History()?;
    let project = ProjectId::fresh();
    let sessions = [SessionId::fresh(), SessionId::fresh()];
    let mut keys = Vec::new();
    let result = (|| -> windows_core::Result<bool> {
        for session in sessions {
            let item = prepare(&alert(session, project))?;
            item.SetSuppressPopup(true)?;
            keys.push((item.Group()?, item.Tag()?));
            notifier.Show(&item)?;
        }
        for _ in 0..40 {
            let mut seen = [false; 2];
            for item in history.GetHistoryWithId(&app)? {
                let key = (item.Group()?, item.Tag()?);
                if let Some(i) = keys.iter().position(|k| k == &key) {
                    seen[i] = true;
                }
            }
            if seen == [true, true] {
                return Ok(true);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        Ok(false)
    })();
    for (group, tag) in keys {
        history.RemoveGroupedTagWithId(&tag, &group, &app)?;
    }
    assert!(result?);
    Ok(())
}
