#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::Event;

const MARKDOWN: &str = r#"- [x] Заголовки разных уровней
- [ ] Проверка отображения в харнесе

8. Математические выражения

Встроенная формула $E = mc^2$ и отдельный математический блок.

$$
\sum_{k=1}^{n} k = \frac{n(n+1)}{2}
$$"#;

#[test]
fn task_boxes_and_native_math() {
    let shop = Workshop::new();
    let mut s = shop.start(true, 1440, 960, 1.);
    s.event(Event::ThemeChanged { dark: true });
    s.event(Event::ReducedMotion(true));
    s.say(0, &format!("text {MARKDOWN}"));
    s.wait("task markers", |tree| has(tree, Role::Text, "Выполнено") && has(tree, Role::Text, "Не выполнено"));
    s.wait("display equation", |tree| has(tree, Role::Text, "\\sum") && !has(tree, Role::Button, "Остановить"));
    s.shot("v3-task-math-ru");
    s.event(Event::ThemeChanged { dark: false });
    s.resize(1920, 1440, 1.5);
    s.shot("v3-task-math-ru-light-150");
    s.close();
}
