#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use syntra_core::{
    event::{AgentEvent, ProviderKind, Scope, SessionEvent, TurnOrigin, TurnOutcome},
    ids::{ConnectionId, PaneId, ProjectId, SessionId, TabId, WindowId, WorkspaceId},
    layout::{Axis, Layout, LayoutState, Node, Pane, Split, Tab},
    session::SessionState,
    target::{Target, TargetPath},
};
use syntra_store::{Language, Project, SessionMeta, Settings, Store, Workspace, ThemeChoice};
use std::path::PathBuf;

const MARKDOWN: &str = r#"- [x] Заголовки разных уровней
- [ ] Проверка отображения в харнесе

8. Математические выражения

Встроенная формула $E = mc^2$ и отдельный математический блок.

$$
\sum_{k=1}^{n} k = \frac{n(n+1)}{2}
$$"#;
const CODE: &str = r##"### Разбор конфигурации

```rust
#[derive(Debug)]
struct Job { path: String, cost: u32 }

fn dispatch(job: &Job) -> Result<(), Error> {
    let count = 42;
    println!("{}\n", job.path); // отдельная строка
    Ok(())
}
```

```typescript
type User = { name: string, active: boolean }
const greet = (user: User) => console.log(user.name)
```

```python
def summarize(records: list):
    return [r.title for r in records if r.enabled]
```

```sql
SELECT id, name FROM projects WHERE active = true;
```

[Руководство по проекту](https://example.org/guide?chapter=2)"##;

#[test]
#[ignore = "Creates an isolated native UI fixture in an empty directory"]
fn window_scene() {
    let base = PathBuf::from(std::env::var_os("SYNTRA_SCENE").unwrap());
    assert!(base.is_absolute());
    std::fs::create_dir_all(&base).unwrap();
    assert!(std::fs::read_dir(&base).unwrap().next().is_none());
    let links = std::env::var("SYNTRA_LINKS").as_deref() == Ok("1");
    let rich = links || std::env::var("SYNTRA_RICH").as_deref() == Ok("1");
    let english = std::env::var("SYNTRA_EN").as_deref() == Ok("1");
    let review = std::env::var("SYNTRA_REVIEW_SCENE").as_deref() == Ok("1");
    let gallery = std::env::var("SYNTRA_GALLERY").as_deref() == Ok("1");
    let root_dir = base.join("Garden");
    std::fs::create_dir(&root_dir).unwrap();
    let root = TargetPath { target: Target::Local, path: root_dir.to_str().unwrap().into() };
    let project = ProjectId(2);
    let workspace = WorkspaceId(10);
    let store = Store::open(base.join("syntra.db")).unwrap();
    store.create_project(Project { id: project, name: "Garden".into(), workspaces: vec![Workspace { id: workspace, root: root.clone() }], icon_revision: 0, has_icon: false, archived: false, collapsed: false, order: 1 }).unwrap().wait().unwrap();
    let icon = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/icon/hicolor/128x128/apps/syntra.png");
    if icon.is_file() {
        store.set_icon(project, 1, Some(std::fs::read(&icon).unwrap())).unwrap().wait().unwrap();
    }
    if gallery || review {
        std::fs::copy(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/screenshots/syntra_main.png"), root_dir.join("review.png")).unwrap();
        std::fs::copy(&icon, root_dir.join("icon.png")).unwrap();
    }
    let mut children = Vec::new();
    for i in 0..2 {
        let session = SessionId(100 + i);
        let at = 1780000000000 - i as i64 * 1000;
        store
            .create_session(SessionMeta {
                history: Default::default(),
                id: session,
                project,
                workspace,
                root: root.clone(),
                provider: if i == 0 { ProviderKind::Codex } else { ProviderKind::Claude },
                facts: None,
                external_id: None,
                title: if english { "Project review" } else { "Обзор проекта" }.into(),
                titled_by_user: true,
                settings: Default::default(),
                pinned: false,
                archived: false,
                created_ms: at,
                active_ms: at,
            })
            .unwrap()
            .wait()
            .unwrap();
        if i == 0 || rich {
            let connection = ConnectionId(200 + i);
            let mut state = SessionState::new(session, Default::default());
            state.connecting(connection);
            let corner_links;
            let answer = if review && english {
                r#"![Preview](review.png)

Figure 1. Two chats in one window.

1. [Overview](https://example.org/overview)
2. [Keyboard shortcuts](https://example.org/keys)
3. [Environments](https://example.org/hosts)
4. [Usage](https://example.org/usage)

- [x] Open a project
- [ ] Check the results

For $n = 8$, the sum is

$$
\sum_{k=1}^{n} k = \frac{n(n+1)}{2}
$$

> Keep the first chat open for comparison."#
            } else if review {
                r#"![Обзор](review.png)

Рис. 1. Два чата в одном окне.

1. [Обзор](https://example.org/overview)
2. [Горячие клавиши](https://example.org/keys)
3. [Среды выполнения](https://example.org/hosts)
4. [Лимиты](https://example.org/usage)

- [x] Открыть проект
- [ ] Проверить результат

Для $n = 8$ сумма равна

$$
\sum_{k=1}^{n} k = \frac{n(n+1)}{2}
$$

> Оставьте первый чат открытым для сравнения."#
            } else if links {
                corner_links = "[Документация проекта](https://example.org/help) ".repeat(238);
                &corner_links
            } else if gallery {
                "![Обзор](review.png)\n\n![Иконка](icon.png)"
            } else if rich {
                if i == 0 {
                    MARKDOWN
                } else {
                    CODE
                }
            } else if english {
                "Hello! What would you like to work on?"
            } else {
                "Привет! С чего начнём?"
            };
            let prompt = if review && english {
                "Show me the project overview"
            } else if review {
                "Покажи обзор проекта"
            } else if gallery {
                "Покажи снимки"
            } else if rich {
                if i == 0 {
                    "Проверь разметку"
                } else {
                    "Покажи примеры кода"
                }
            } else if english {
                "Hello!"
            } else {
                "Привет!"
            };
            for (n, event) in [
                AgentEvent::UserMessage { key: "prompt".into(), text: prompt.into(), steering: false },
                AgentEvent::TurnStarted { turn: "t1".into(), origin: TurnOrigin::User { message: "prompt".into() } },
                AgentEvent::TextFinished { key: "answer".into(), text: answer.into() },
                AgentEvent::TurnEnded { turn: "t1".into(), outcome: TurnOutcome::Completed },
            ]
            .into_iter()
            .enumerate()
            {
                assert!(state.apply(SessionEvent { session, connection, scope: Scope::Foreground, at_ms: at + n as i64 * 1000, event }));
            }
            let ticket = store.commit(vec![state.take_batch().unwrap()], |_, _| {}).unwrap();
            store.flush().unwrap();
            ticket.wait().unwrap();
        }
        let tab = TabId(10000 + i);
        children.push(Node::Pane(Pane { id: PaneId(20 + i), active: Some(tab), tabs: vec![Tab { id: tab, session: Some(session), pinned: false }] }));
    }
    let layout = Layout::try_from(LayoutState { root: Some(Node::Split(Split { axis: Axis::Horizontal, children, weights: vec![0.5; 2] })), focused: Some(PaneId(20)), ..Default::default() }).unwrap();
    store.save_layout(WindowId(1), layout).unwrap().wait().unwrap();
    store
        .save_settings(Settings {
            sidebar_width: if review { 220. } else { Settings::default().sidebar_width },
            sidebar_open: !links,
            language: if english { Language::English } else { Language::Russian },
            theme: if english { ThemeChoice::Light } else { ThemeChoice::Dark },
            ..Default::default()
        })
        .unwrap()
        .wait()
        .unwrap();
    store.flush().unwrap();
}
