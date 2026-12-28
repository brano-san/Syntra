use super::*;

#[test]
#[ignore = "D3D11 single-frame readback and timing"]
fn scroll_visible_text() {
    for words in [10_000, 100_000, 1_000_000, 1_100_000] {
        let missing = measure(words);
        assert_eq!(missing, 0);
    }
}

fn measure(words: usize) -> usize {
    let (mut scene, updates) = fixture::workspace(Case::Scroll(words));
    let mut screen = Offscreen::new(1920, 1080, 1., false).unwrap();
    let mut desk = stage::Desk::default();
    frame(&mut scene, &mut screen);
    for update in updates {
        scene.0.update(update);
    }
    for _ in 0..10 {
        frame(&mut scene, &mut screen);
    }
    let mut times = Vec::new();
    let mut missing = 0;
    let mut worst = 0;
    let start = Instant::now();
    for i in 0..160 {
        scene.1 = Some(start + Duration::from_millis(i * 16));
        let dy = match i {
            0 => 2_000_000_000.,
            1..40 => -66.,
            40..56 => 100.,
            56..112 => -380.,
            _ => 300.,
        };
        scene.event(Event::Wheel { x: 720., y: 400., dx: 0., dy: dy / 66., precise: true, mods: Mods::NONE }, &mut desk);
        let (_, t) = frame(&mut scene, &mut screen);
        times.push(t);
        let shot = screen.capture().unwrap();
        let mut blank = 0;
        let mut largest = 0;
        for row in shot.rgba.as_chunks::<{ 1920 * 4 }>().0.iter().skip(128).take(670) {
            if row[920 * 4] != 43 || row[452 * 4..940 * 4].as_chunks::<4>().0.iter().any(|p| p[1] > 126) {
                blank = 0;
            } else {
                blank += 1;
                largest = largest.max(blank);
            }
        }
        let failed = largest > 100;
        if i == 125 || failed && largest > worst {
            if let Some(dir) = env::var_os("SYNTRA_SHOTS") {
                let path = std::path::Path::new(&dir).join(format!("scroll-{words}-{}.png", if i == 125 { "reversal" } else { "gap" }));
                stage::png(std::fs::File::create(path).unwrap(), 1920, 1080, &shot.rgba);
            }
        }
        missing += usize::from(failed);
        worst = worst.max(largest);
    }
    times.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let prep = (times[79][0], times[151][0]);
    times.sort_by(|a, b| a[2].total_cmp(&b[2]));
    println!("words={words} blank={missing}/160 max_gap={worst} prepare_ms={:.3}/{:.3} total_ms={:.3}/{:.3} max_ms={:.3} over_16ms={}", prep.0, prep.1, times[79][2], times[151][2], times[159][2], times.iter().filter(|t| t[2] > 16.67).count());
    missing
}

#[test]
fn latest_overlay() {
    use syntra_core::{
        ids::SessionId,
        session::{Batch, Change},
        event::Scope,
        transcript::{Block, BlockId, Body, Patch},
        document::BlockMeta,
    };
    let (mut scene, updates) = fixture::workspace_at(Case::Scroll(10_000), syntra_core::records::Language::Russian, 1000);
    let mut screen = Offscreen::new(1920, 1080, 1., false).unwrap();
    let mut desk = stage::Desk::default();
    let mut from = 0;
    let mut next = 0;
    frame(&mut scene, &mut screen);
    for update in updates {
        if let Update::Session(b) = &update {
            if b.session == SessionId(1) {
                from = b.through;
                for change in b.changes.iter() {
                    if let Change::Block { patch, .. } = change {
                        next = next.max(patch.block().0 + 1);
                    }
                }
            }
        }
        scene.0.update(update);
    }
    for _ in 0..5 {
        frame(&mut scene, &mut screen);
    }
    scene.event(Event::Wheel { x: 720., y: 400., dx: 0., dy: 22., precise: true, mods: Mods::NONE }, &mut desk);
    let now = Instant::now();
    scene.1 = Some(now);
    frame(&mut scene, &mut screen);
    for n in 0..3 {
        let block = Arc::new(Block { id: BlockId(next + n), revision: 1, at_ms: 0, body: Body::Assistant { key: format!("added-{n}").into(), text: "Reply".into(), complete: true, summary: None, duration_ms: None } });
        let patch = Patch::Put { meta: BlockMeta::of(&block), block };
        scene.0.update(Update::Session(Batch { session: SessionId(1), from, through: from + 1, changes: Arc::new(vec![Change::Block { stream: Scope::Foreground, patch }]) }));
        from += 1;
        scene.1 = Some(now + Duration::from_millis(100 * (n + 1) as u64));
        frame(&mut scene, &mut screen);
    }
    let tree = scene.accessibility().unwrap();
    let button = tree.nodes.iter().find(|n| n.role == Role::Button && n.name.contains("3 новых сообщения")).unwrap();
    if let Some(dir) = env::var_os("SYNTRA_SHOTS") {
        stage::png(std::fs::File::create(std::path::Path::new(&dir).join("unread.png")).unwrap(), 1920, 1080, &screen.capture().unwrap().rgba);
    }
    scene.event(Event::A11yInvoke(button.id), &mut desk);
    frame(&mut scene, &mut screen);
    assert!(!stage::has(&scene.accessibility().unwrap(), Role::Button, "3 новых сообщения"));
}
