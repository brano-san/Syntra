pub(crate) const INLINE_APPROVALS: bool = false;
use crate::effect::Effect;
use crate::model::{ViewState, Scroll, Leaf, TextPosition};
use crate::strings::{Label as L, Lang};
use crate::ui::{Ui, TextRole};
use melro_core::document::{Document, Applied};
use melro_core::event::Scope;
use melro_core::ids::SessionId;
use melro_core::session::SessionStatus;
use melro_core::target::TargetPath;
use melro_core::transcript::{BlockId, Body, Delivery};
use melro_gfx::a11y::{Node, Role};
use melro_gfx::input::{CursorIcon, Event, Key};
use melro_gfx::render::Rect;
use melro_gfx::text::TextBackend;
pub(crate) use melro_gfx::paragraph::Paragraph;
use melro_gfx::paragraph::Span;
use std::ops::Range;
use std::sync::Arc;
#[derive(Default)]
pub struct LayoutBudget {
    max: usize,
}
pub struct DocContext<'a> {
    pub root: &'a TargetPath,
    pub status: &'a SessionStatus,
    pub find: &'a str,
    pub budget: &'a LayoutBudget,
    pub leaves: &'a [LeafPage],
    pub images: &'a [ImageInfo],
}
pub struct LeafPage {
    pub block: BlockId,
    pub leaf: Leaf,
    pub revision: u32,
    pub from: u64,
    pub text: Arc<str>,
    pub total: u64,
}
pub struct ImageInfo {
    pub key: u64,
    pub width: u32,
    pub height: u32,
    pub error: Option<String>,
}
#[derive(Default)]
pub struct Response {
    pub redraw: bool,
    pub capture: bool,
    pub cursor: CursorIcon,
    pub clipboard: Option<String>,
    pub pending: Option<u64>,
    pub retry: Option<BlockId>,
}
#[derive(Default)]
pub struct FrameStats {
    pub visible: Range<u32>,
    pub keep: Range<u32>,
    pub pending: bool,
}
pub struct TranscriptView {
    session: SessionId,
    state: ViewState,
    count: usize,
    loading: Option<Range<u32>>,
    nodes: Vec<Node>,
    retry: Vec<(Rect, BlockId)>,
}
impl TranscriptView {
    pub fn new(session: SessionId, state: ViewState) -> Self {
        Self { session, state, count: 0, loading: None, nodes: vec![], retry: vec![] }
    }
    pub fn state(&self) -> ViewState {
        self.state.clone()
    }
    pub fn loaded(&mut self, requested: Range<u32>) {
        if self.loading.as_ref() == Some(&requested) {
            self.loading = None
        }
    }
    pub fn sync(&mut self, _: Applied, d: &Document) {
        self.count = d.len()
    }
    pub fn release_layout(&mut self) {
        self.nodes = Vec::new();
        self.retry = Vec::new()
    }
    pub fn following(&self) -> bool {
        matches!(self.state.scroll, Scroll::Follow)
    }
    pub fn unread_below(&self) -> usize {
        self.count.saturating_sub(self.state.read_until.map_or(0, |b| b.0 as usize + 1))
    }
    pub fn jump_to_latest(&mut self) {
        self.state.scroll = Scroll::Follow
    }
    pub fn reveal(&mut self, block: BlockId) {
        self.state.scroll = Scroll::Reading { at: TextPosition { block, leaf: Leaf::Text, byte: 0, after: false }, offset: 0. }
    }
    pub fn accessibility(&self, parent: u64, out: &mut Vec<Node>) {
        out.extend(self.nodes.iter().cloned().map(|mut n| {
            n.parent = Some(parent);
            n
        }))
    }
    fn end(&self) -> u32 {
        match self.state.scroll {
            Scroll::Follow => self.count as u32,
            Scroll::Reading { at, .. } => (at.block.0 + 1).min(self.count as u32),
        }
    }
    pub fn event(&mut self, e: &Event, _: Rect, _: &mut Document, _: &DocContext, _: &mut Vec<Effect>) -> Response {
        let mut response = Response::default();
        let d = match e {
            Event::Wheel { dy, .. } if *dy != 0. => {
                if *dy > 0. {
                    -1
                } else {
                    1
                }
            }
            Event::Key { key: Key::PageUp, pressed: true, .. } => -4,
            Event::Key { key: Key::PageDown, pressed: true, .. } => 4,
            Event::MouseDown { x, y, .. } => {
                response.retry = self.retry.iter().find(|(r, _)| r.contains(*x, *y)).map(|(_, b)| *b);
                return response;
            }
            _ => return response,
        };
        let next = self.end().saturating_add_signed(d).max(1);
        if next >= self.count as u32 {
            self.jump_to_latest()
        } else {
            self.reveal(BlockId(next - 1))
        }
        response.redraw = true;
        response
    }
    pub fn frame<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, d: &mut Document, ctx: &DocContext, out: &mut Vec<Effect>) -> FrameStats {
        let l = Lang(ui.russian);
        let p = ui.palette;
        let k = ui.scale;
        let width = (r.w - if r.w < 420. * k { 24. * k } else { 40. * k }).clamp(1., 760. * k);
        let r = r.inset((r.w - width) * 0.5, 0.);
        self.count = d.len();
        self.nodes.clear();
        self.retry.clear();
        let end = self.end();
        let keep = end.saturating_sub(64)..end;
        if let Some(blocks) = d.missing(keep.clone()).filter(|_| self.loading.is_none()) {
            self.loading = Some(blocks.clone());
            out.push(Effect::LoadBlocks { session: self.session, stream: self.state.stream.clone().map_or(Scope::Foreground, Scope::Worker), blocks })
        }
        let mut y = r.bottom() - 12. * k;
        let mut start = end;
        for i in keep.clone().rev() {
            if y <= r.y {
                break;
            }
            let Some(b) = d.block(BlockId(i)) else { break };
            start = i;
            let mut user = None;
            let mut caption = false;
            let info;
            let text = match &b.body {
                Body::User { text, delivery, .. } => {
                    user = Some(*delivery);
                    text.as_ref()
                }
                Body::Assistant { text, .. } => text,
                Body::Notice { text, .. } => text,
                Body::Work(g) => {
                    caption = true;
                    info = format!("{} · {}", l.t(L::Work), g.operations.len());
                    &info
                }
                Body::Approval { .. } => {
                    caption = true;
                    l.t(L::Attention)
                }
                Body::Plan { proposal, .. } => proposal.as_deref().unwrap_or(l.t(L::Plan)),
                Body::Boundary { .. } => l.t(L::Boundary),
                Body::Image { alt, .. } => {
                    if alt.is_empty() {
                        l.t(L::Image)
                    } else {
                        alt
                    }
                }
            };
            let cap = ctx.budget.max.max(8192);
            let text = &text[..text.floor_char_boundary(cap.min(text.len()))];
            let role = if caption { TextRole::Control } else { TextRole::Prose };
            let color = if caption { p.secondary } else { p.text };
            let mut span = Span::new(0..text.len(), ui.style(role), color);
            if !ctx.find.is_empty() && text.contains(ctx.find) {
                span.background = Some(p.selection)
            }
            let spans = [span];
            let w = if user.is_some() { r.w * 0.85 - 24. * k } else { r.w };
            let mut para = Paragraph::new(text, &spans, w.max(1.), ui.line_height(role), 32. * k, true);
            para.layout(ui.gfx);
            let width = para.lines().iter().map(|l| l.width).fold(0., f32::max);
            let mut x = r.x;
            if let Some(delivery) = user {
                let label = l.t(match delivery {
                    Delivery::Sent => L::Sent,
                    Delivery::Queued => L::Queued,
                    Delivery::Rejected => L::Rejected,
                    Delivery::Accepted => L::Accepted,
                    Delivery::Unconfirmed => L::Unconfirmed,
                });
                let label = if delivery == Delivery::Unconfirmed { format!("{label} · {}", l.t(L::Retry)) } else { label.into() };
                let label_w = ui.measure(&label, TextRole::Caption);
                let row = Rect::new(r.right() - label_w, y - 20. * k, label_w, 20. * k);
                if delivery == Delivery::Unconfirmed {
                    self.retry.push((row, b.id))
                }
                ui.label(row, &label, TextRole::Caption, p.secondary);
                y -= 28. * k;
                x = r.right() - width - 12. * k;
                ui.gfx.dl.round_rect(Rect::new(x - 12. * k, y - para.height() - 8. * k, width + 24. * k, para.height() + 16. * k), p.input, 12. * k)
            }
            y -= para.height();
            para.draw(ui.gfx, x, y, 0..para.lines().len(), r);
            let mut n = Node::new(self.session.0.wrapping_add(i as u64), None, Role::Text, text, Rect::new(x, y, width, para.height()));
            n.help = Some(ctx.root.path.to_string());
            if ctx.status.approvals.iter().any(|a| a.block == b.id) {
                n.role = Role::Alert
            }
            for page in ctx.leaves.iter().filter(|v| v.block == b.id && v.revision == b.revision) {
                n.value = Some(format!("{:?} {}/{}", page.leaf, page.from, page.total))
            }
            if let Body::Image { .. } = &b.body {
                if let Some(im) = ctx.images.iter().find(|v| v.key == i as u64) {
                    n.value = Some(im.error.clone().unwrap_or_else(|| format!("{} × {}", im.width, im.height)))
                }
            }
            self.nodes.push(n);
            y -= if user.is_some() { 26. * k } else { 16. * k };
        }
        if self.following() {
            self.state.read_until = end.checked_sub(1).map(BlockId)
        }
        FrameStats { visible: start..end, keep, pending: false }
    }
}
