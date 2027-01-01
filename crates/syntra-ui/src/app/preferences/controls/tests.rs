use super::*;
use syntra_gfx::testing::TestText;

#[test]
fn sign_in_details_wrap_next_to_or_above_the_button_without_losing_a_word() {
    let scope = QuotaScope { provider: ProviderKind::ANTIGRAVITY, target: Target::Local, login: None };
    let detail = "Используется окружение CLI. Запросы к API могут оплачиваться отдельно.";
    let item = Item::new("Использовать настроенный ключ Gemini API", A::Authenticate(Box::new(scope), AuthMethod::Agent("gemini-api-key".into()))).help(detail);
    for (width, text_scale) in [(320., 1.), (420., 1.), (420., 1.5), (700., 1.), (1100., 1.)] {
        let mut gfx = Gfx::new(TestText, 1024);
        let mut ui = Ui { reading_width: 760., activity_detail: Default::default(), gfx: &mut gfx, palette: crate::theme::DARK, scale: 1., text_scale, now: Instant::now(), now_ms: 0, pointer: None, russian: true, animate: false, next_frame: None };
        let card = geometry(&mut ui, &item, width, 0.);
        assert_eq!(card.hint.join(" "), detail, "{width}");
        let room = if card.stack { width - 32. } else { width - 32. - card.control - 10. };
        assert!(card.hint.iter().all(|line| ui.measure(line, Style::Caption) <= room), "{width}");
        let lines = ui.line_height(Style::Caption) * card.hint.len() as f32;
        let button = 32. * text_scale.max(1.);
        assert!(card.height >= if card.stack { lines + button } else { lines.max(button) }, "{width}");
    }
}
