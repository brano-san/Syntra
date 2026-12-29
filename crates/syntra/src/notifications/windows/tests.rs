use super::*;
use syntra_core::ids::{ProjectId, SessionId};

fn alert(session: SessionId, project: ProjectId) -> Alert {
    Alert { destination: Some(Destination { session, project, block: None }), title: "Review startup logs".into(), body: "Aster · Work completed".into(), sound: false, quiet: true }
}

#[test]
fn feedback29_windows_group_is_bound_to_session_without_replacing_other_events() -> windows_core::Result<()> {
    windows_core::init_mta()?;
    let first = prepare(&alert(SessionId(1), ProjectId(3)))?;
    let next = prepare(&alert(SessionId(1), ProjectId(3)))?;
    let second = prepare(&alert(SessionId(2), ProjectId(3)))?;
    let lines = first.Content()?.GetElementsByTagName(&HSTRING::from("text"))?;
    assert_eq!(lines.Length()?, 2);
    assert_eq!(lines.Item(0)?.InnerText()?, "Review startup logs");
    assert_eq!(lines.Item(1)?.InnerText()?, "Aster · Work completed");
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
    let messages = ["Syntra · Work completed", "Syntra · Work stopped", "Syntra · Limit reached · Scheduled for 15:45", "Work completed"];
    let sessions = messages.map(|_| SessionId::fresh());
    let mut keys = Vec::new();
    let result = (|| -> windows_core::Result<bool> {
        for (i, session) in sessions.into_iter().enumerate() {
            let mut notice = alert(session, if i == 3 { ProjectId(0) } else { project });
            notice.body = messages[i].into();
            let item = prepare(&notice)?;
            item.SetSuppressPopup(true)?;
            keys.push((item.Group()?, item.Tag()?));
            notifier.Show(&item)?;
        }
        for _ in 0..40 {
            let mut seen = [false; 4];
            for item in history.GetHistoryWithId(&app)? {
                let key = (item.Group()?, item.Tag()?);
                if let Some(i) = keys.iter().position(|k| k == &key) {
                    let text = item.Content()?.GetElementsByTagName(&HSTRING::from("text"))?;
                    seen[i] = text.Length()? == 2 && text.Item(0)?.InnerText()? == "Review startup logs" && text.Item(1)?.InnerText()? == messages[i];
                }
            }
            if seen == [true; 4] {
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
