#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};

const FLOW: &str = r#"~~~mermaid
flowchart LR
A[Изменения] --> B{Тесты?}
B -->|Да| C(Сборка)
B -->|Нет| D[Исправить]
~~~"#;

const MATH: &str = r#"Вектор $\vec{v}\in\mathbb{R}^2$, оценка $\hat{x}$ и среднее $\bar{x}$.

$$
A=\begin{bmatrix}a&b\\c&d\end{bmatrix}
\quad \vec{v}=\begin{pmatrix}x\\y\end{pmatrix}
\quad \binom{n}{k}=\frac{n!}{k!(n-k)!}
$$

$$
f(x)=\begin{cases}x^2 & x\ge 0\\-x & x<0\end{cases}
$$"#;

#[test]
fn flowchart_source_toggle_display_math_and_unsupported_source() {
    let shop = Workshop::new();
    let mut s = shop.start(true, 1320, 960, 1.);
    s.event(Event::ReducedMotion(true));
    s.say(0, &format!("text {FLOW}\n\n{MATH}"));
    s.wait("native diagram and math", |t| has(t, Role::Image, "Блок-схема Mermaid") && has(t, Role::Text, "\\begin{cases}") && !has(t, Role::Button, "Остановить"));
    s.shot("native-mermaid-math-ru");
    s.click(Role::ToggleButton, "Исходник");
    s.wait("original Mermaid", |t| has(t, Role::Text, "B -->|Нет|") && !has(t, Role::Image, "Блок-схема Mermaid"));
    s.shot("native-mermaid-source-ru");
    s.click(Role::ToggleButton, "Схема");
    s.event(Event::ThemeChanged { dark: false });
    s.resize(720, 1130, 1.5);
    s.key(Key::End, Mods::CTRL);
    s.wait("narrow diagram", |t| has(t, Role::Image, "Блок-схема Mermaid"));
    s.shot("native-mermaid-math-narrow");
    s.resize(1270, 900, 1.);
    s.say(0, "text ~~~mermaid\ngraph TD\nA-->B\nclick A \"https://example.test/\"\n~~~");
    s.key(Key::End, Mods::CTRL);
    s.wait("unsupported as source", |t| count(t, Role::Text, "click A \"https://example.test/\"") == 1 && !has(t, Role::Button, "Остановить"));
    assert!(!has(&s.tree(), Role::Link, "example.test"));
    s.shot("native-mermaid-fallback");
    s.close();
}
