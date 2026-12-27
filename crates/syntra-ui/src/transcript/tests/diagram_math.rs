use super::*;

const FLOW: &str = "flowchart LR\nA[Input] --> B{Valid?}\nB -->|Yes| C(Save)\nB -->|No| D[Edit]\n";

#[test]
fn mermaid_preview_can_show_and_copy_the_original_and_scroll() {
    let mut t = Test::new(vec![prose(0, &format!("~~~mermaid\n{FLOW}~~~"))]);
    t.area.w = 270.;
    t.frame();
    assert!(t.view.interact.nodes.iter().any(|n| n.role == Role::Image && n.help.as_deref() == Some(FLOW)));
    let area = t.view.interact.bars.iter().find(|b| b.horizontal && b.max > 0.).unwrap().area;
    t.event(Event::Wheel { x: area.x + 5., y: area.y + 5., dx: 1., dy: 0., precise: true, mods: Mods::NONE });
    t.frame();
    assert!(t.view.interact.bars.iter().any(|b| b.horizontal && b.position > 0.));
    let copy = t.action(|a| matches!(a, Action::Copy(..)));
    assert_eq!(t.event(Event::A11yInvoke(copy)).clipboard.as_deref(), Some(FLOW));
    for source in [true, false] {
        let toggle = t.action(|a| matches!(a, Action::CodeOption(_, code::OptionKind::Source)));
        t.event(Event::A11yInvoke(toggle));
        t.frame();
        assert_eq!(t.view.interact.nodes.iter().any(|n| n.role == Role::Image), !source);
        assert_eq!(t.view.interact.texts.iter().any(|hit| hit.laid.rich.text.contains("B{Valid?}")), source);
    }
}

#[test]
fn mermaid_stream_invalidates_preview_when_later_input_requires_the_source() {
    let mut source = format!("~~~mermaid\n{FLOW}");
    let mut t = Test::new(vec![prose(0, &source)]);
    t.frame();
    assert!(t.view.interact.nodes.iter().any(|n| n.role == Role::Image));
    append(&mut t, &mut source, 2, "click A \"https://example.test/\"\n~~~");
    assert!(!t.view.interact.nodes.iter().any(|n| matches!(n.role, Role::Image | Role::Link)));
    assert!(t.view.interact.texts.iter().any(|hit| hit.laid.rich.text.starts_with("click A")));
    assert!(t.out.is_empty());
}

#[test]
fn mermaid_fallback_never_interprets_markup_links_or_directives() {
    for unsupported in [
        "flowchart TD\nA-->B\nclick A \"https://example.test/\"",
        "graph TD\nA[<script>run()</script>] --> B",
        "graph LR\nA-->B\nB-->A",
        "flowchart TB\nA -->|unfinished B",
        "flowchart LR\nA --> B\nstyle B fill:red",
        "%%{init: {}}%%\ngraph TD\nA-->B",
        "sequenceDiagram\nAlice->>Bob: Hello",
        "flowchart TB\nA[broken --> B",
        "graph TD\nA[ok]-->B\nA[changed]-->C",
        "flowchart LR\nA --> B\nB --> C\nA --> C",
        "flowchart LR\nA---oB",
        "graph TB\nA---xB",
    ] {
        let mut t = Test::new(vec![prose(0, &format!("~~~mermaid\n{unsupported}\n~~~"))]);
        t.frame();
        assert!(!t.view.interact.nodes.iter().any(|n| matches!(n.role, Role::Image | Role::Link)), "{unsupported}");
        assert!(t.view.interact.texts.iter().any(|hit| hit.laid.rich.text == unsupported.lines().last().unwrap()));
        assert!(!t.view.interact.hits.iter().any(|h| matches!(h.action, Action::Link(..) | Action::Picture(_))));
        assert!(t.out.is_empty());
    }
}

#[test]
fn mermaid_uses_bounded_geometry_and_reuses_layout() {
    let mut test = Test::new(vec![]);
    let mut ui = test.ui();
    let mut cache = cache::Cache::default();
    for dir in ["TD", "TB", "BT", "LR", "RL"] {
        let src = format!("graph {dir}; start[Пуск]-->test -- Да -->done(Готово)");
        let first = cache.diagram(&mut ui, 0, &src).unwrap();
        let again = cache.diagram(&mut ui, 0, &src).unwrap();
        assert!(Rc::ptr_eq(&first, &again));
        assert!(first.width > 0. && first.height > 0.);
    }
    let chain = |n| format!("flowchart TD\n{}", (0..n).map(|i| format!("a{i}")).collect::<Vec<_>>().join("-->"));
    let src = chain(24);
    let mut samples = Vec::new();
    let mut high = 0;
    let mut layouts = Vec::new();
    for _ in 0..100 {
        ui.gfx.begin(DARK.background);
        let start = Instant::now();
        let mut empty = cache::Cache::default();
        let _graph = empty.diagram(&mut ui, 0, &src).unwrap();
        layouts.push(start.elapsed());
        let start = Instant::now();
        let diagram = cache.diagram(&mut ui, 0, &src).unwrap();
        diagram.draw(&mut ui, Rect::new(0., 0., diagram.width, diagram.height));
        samples.push(start.elapsed());
        high = high.max(ui.gfx.dl.instances.len());
    }
    layouts.sort_unstable();
    samples.sort_unstable();
    eprintln!("Mermaid over 100 frames, p95 layout {:?}, p95 cached draw {:?}, {high} instances", layouts[94], samples[94]);
    assert!(high < 4096);
    assert!(cache.diagram(&mut ui, 0, &chain(25)).is_none());
    assert!(cache.diagram(&mut ui, 0, &format!("graph LR\nA[{}] --> B", "x".repeat(4096))).is_none());
}

#[test]
fn native_math_handles_matrices_piecewise_and_accents_without_losing_source() {
    let formulas = |src: &str| {
        let mut t = Test::new(vec![prose(0, src)]);
        t.frame();
        t.view.interact.texts.iter().flat_map(|hit| &hit.laid.formulas).map(|f| f.source.clone()).collect::<Vec<_>>()
    };
    for valid in [
        r"$$\begin{pmatrix}a & b \\ c & d\end{pmatrix}$$",
        r"$$A=\begin{bmatrix}1 & 0 \\ 0 & 1\end{bmatrix}$$",
        r"$$\begin{matrix}\frac{1}{2} & \sqrt{x} \\ 0 & 1\end{matrix}$$",
        r"$$f(x)=\begin{cases}x^2 & x\ge 0 \\ -x & x<0\end{cases}$$",
        r"$$\begin{aligned}x&=1\\y&=2\end{aligned}$$",
        r"$\vec{v}=\hat{x}+\bar{y}$",
        r"$\overline{AB}\perp CD$",
        r"$x\in\mathbb{R}, A\subseteq B$",
        r"$$\binom{n}{k}=\frac{n!}{k!(n-k)!}$$",
    ] {
        assert_eq!(formulas(valid), [valid], "{valid}");
    }
    for invalid in [r"$$\begin{bmatrix}1&2\\3\end{bmatrix}$$", r"$$\begin{cases}a&b\end{aligned}$$", r"$$\begin{pmatrix}a & \input{x}\end{pmatrix}$$", r"$\vec{}$", r"$\mathbb{unknown}$", r"$\binom{n}$"] {
        assert!(formulas(invalid).is_empty(), "{invalid}");
    }
}
