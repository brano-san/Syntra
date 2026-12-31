use crate::dbus::{self, text, Api, Iter};
use syntra_gfx::a11y::{Mark, Node, Role, Tree};
use syntra_gfx::input::Event;

type WindowId = u64;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CString};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Mutex, MutexGuard};
pub(crate) mod portal;
pub use portal::{open_url, open_path, reveal, pick};
const ROOT_PATH: &str = "/org/a11y/atspi/accessible/root";
const NULL_PATH: &str = "/org/a11y/atspi/null";
const NODE_PATH: &str = "/org/a11y/atspi/accessible/w";
const BUS_NAME: &str = "org.a11y.Bus";
const BUS_PATH: &str = "/org/a11y/bus";
const REGISTRY: &str = "org.a11y.atspi.Registry";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const APPLICATION: &str = "org.a11y.atspi.Application";
const COMPONENT: &str = "org.a11y.atspi.Component";
const ACTION: &str = "org.a11y.atspi.Action";
const TEXT: &str = "org.a11y.atspi.Text";
const CACHE: &str = "org.a11y.atspi.Cache";
const CACHE_ITEM: &str = "((so)(so)(so)iiassusau)";
const OBJECT_EVENTS: &str = "org.a11y.atspi.Event.Object";
const FOCUS_EVENTS: &str = "org.a11y.atspi.Event.Focus";
const WINDOW_EVENTS: &str = "org.a11y.atspi.Event.Window";
const UNKNOWN_METHOD: &str = "org.freedesktop.DBus.Error.UnknownMethod";
const UNKNOWN_OBJECT: &str = "org.freedesktop.DBus.Error.UnknownObject";
const UNKNOWN_PROPERTY: &str = "org.freedesktop.DBus.Error.UnknownProperty";
const STATUS_MATCH: &str = "type='signal',sender='org.a11y.Bus',path='/org/a11y/bus',interface='org.freedesktop.DBus.Properties',member='PropertiesChanged'";
const TOOLKIT: &str = "Syntra";
const CALL_TIMEOUT_MS: c_int = 5000;
const TYPE_METHOD_CALL: c_int = 1;
const TYPE_SIGNAL: c_int = 4;
const DATA_REMAINS: c_int = 0;
const APPEARANCE: &str = "org.freedesktop.appearance";
const GNOME_INTERFACE: &str = "org.gnome.desktop.interface";
const ROLE_APPLICATION: (u32, &str) = (75, "application");
const LAYER_WIDGET: u32 = 3;
const LAYER_WINDOW: u32 = 7;

const PROPS: &[(&str, &str)] = &[
    (ACCESSIBLE, "Name"),
    (ACCESSIBLE, "Description"),
    (ACCESSIBLE, "Parent"),
    (ACCESSIBLE, "ChildCount"),
    (ACCESSIBLE, "Locale"),
    (ACCESSIBLE, "AccessibleId"),
    (ACCESSIBLE, "HelpText"),
    (APPLICATION, "ToolkitName"),
    (APPLICATION, "Version"),
    (APPLICATION, "AtspiVersion"),
    (APPLICATION, "Id"),
    (ACTION, "NActions"),
    (TEXT, "CharacterCount"),
    (TEXT, "CaretOffset"),
];

const EDITABLE: &str = "org.a11y.atspi.EditableText";
static LISTENING: AtomicBool = AtomicBool::new(false);
static WAKE: AtomicI32 = AtomicI32::new(-1);
static HUB: Mutex<Hub> = Mutex::new(Hub { windows: Vec::new(), events: Vec::new() });

struct Win {
    id: WindowId,
    origin: (i32, i32),
    active: bool,

    index: HashMap<u64, usize>,
    children: Vec<Vec<usize>>,
    parents: Vec<usize>,
    tree: Tree,
}

struct Hub {
    windows: Vec<Win>,
    events: Vec<Ev>,
}

fn hub() -> MutexGuard<'static, Hub> {
    HUB.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Ref {
    Null,
    App,
    Node(WindowId, u64),
    Other(String, String),
}

impl Ref {
    pub(crate) fn path(&self) -> String {
        match self {
            Ref::Null => NULL_PATH.into(),
            Ref::App => ROOT_PATH.into(),
            Ref::Node(w, id) => format!("{NODE_PATH}{w}n{id:x}"),
            Ref::Other(_, p) => p.clone(),
        }
    }

    pub(crate) fn parse(path: &str) -> Option<Ref> {
        if path == ROOT_PATH {
            return Some(Ref::App);
        }
        let (w, id) = path.strip_prefix(NODE_PATH)?.split_once('n')?;
        Some(Ref::Node(w.parse().ok()?, u64::from_str_radix(id, 16).ok()?))
    }

    pub(crate) fn bus<'a>(&'a self, me: &'a str) -> &'a str {
        match self {
            Ref::Other(bus, _) => bus,
            _ => me,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum V {
    S(String),
    I(i32),
    U(u32),
    Fd(i32),
    N(i16),
    B(bool),
    D(f64),
    Ref(Ref),
    Refs(Vec<Ref>),
    Strs(Vec<String>),
    FileFilter(String, Vec<String>),
    Words([u32; 2]),
    Dict(Vec<(String, String)>),
    Tuple(Vec<V>),
    Var(Box<V>),
    Actions(Vec<(String, String, String)>),
    Empty(&'static str),
    Props(Vec<(String, V)>),
}

impl V {
    pub(crate) fn sig(&self) -> String {
        match self {
            V::S(_) => "s".into(),
            V::I(_) => "i".into(),
            V::U(_) => "u".into(),
            V::Fd(_) => "h".into(),
            V::N(_) => "n".into(),
            V::B(_) => "b".into(),
            V::D(_) => "d".into(),
            V::Ref(_) => "(so)".into(),
            V::Refs(_) => "a(so)".into(),
            V::Strs(_) => "as".into(),
            V::FileFilter(..) => "a(sa(us))".into(),
            V::Words(_) => "au".into(),
            V::Dict(_) => "a{ss}".into(),
            V::Tuple(vs) => format!("({})", vs.iter().map(V::sig).collect::<String>()),
            V::Var(_) => "v".into(),
            V::Actions(_) => "a(sss)".into(),
            V::Empty(item) => format!("a{item}"),
            V::Props(_) => "a{sv}".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Arg {
    UnixFd,
    S(String),
    I(i64),
    D(f64),
    L(Vec<Arg>),
}

fn int(a: Option<&Arg>) -> i64 {
    match a {
        Some(Arg::I(i)) => *i,
        Some(Arg::L(v)) => int(v.first()),
        _ => 0,
    }
}

fn word(a: Option<&Arg>) -> &str {
    match a {
        Some(Arg::S(s)) => s,
        _ => "",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Ev {
    pub at: Ref,
    pub iface: &'static str,
    pub member: &'static str,
    pub detail: &'static str,
    pub d1: i32,
    pub d2: i32,
    pub any: V,
}

impl Ev {
    fn object(at: Ref, member: &'static str, detail: &'static str, d1: i32, any: V) -> Self {
        Ev { at, iface: OBJECT_EVENTS, member, detail, d1, d2: 0, any }
    }
}

fn state_event(at: Ref, detail: &'static str, on: bool) -> Ev {
    Ev::object(at, "StateChanged", detail, on.into(), V::I(0))
}

pub(crate) fn listening() -> bool {
    LISTENING.load(Ordering::Acquire)
}

fn poke() {
    let fd = WAKE.load(Ordering::Acquire);
    if fd >= 0 {
        // SAFETY: The event descriptor and buffer remain valid during this system call.
        unsafe { libc::write(fd, [1u8].as_ptr().cast(), 1) };
    }
}

impl Win {
    fn build(mut tree: Tree, origin: (i32, i32), active: bool) -> Option<Self> {
        if !active {
            tree.focus = None;
        }
        let root = tree.nodes.iter().position(|n| n.parent.is_none())?;
        tree.nodes[..=root].rotate_right(1);
        let index: HashMap<_, _> = tree.nodes.iter().enumerate().map(|(i, n)| (n.id, i)).collect();
        if index.len() != tree.nodes.len() {
            return None;
        }
        let mut children = vec![Vec::new(); tree.nodes.len()];
        let mut parents = vec![0; tree.nodes.len()];
        for (i, n) in tree.nodes.iter().enumerate().skip(1) {
            let parent = n.parent.and_then(|id| index.get(&id).copied()).unwrap_or(0);
            parents[i] = parent;
            children[parent].push(i);
        }
        let mut pending = vec![0];
        let mut count = 0;
        while let Some(k) = pending.pop() {
            count += 1;
            pending.extend(children[k].iter().copied());
        }
        (count == tree.nodes.len()).then_some(Self { id: 1, tree, active, origin, index, children, parents })
    }
    fn root(&self) -> Ref {
        Ref::Node(self.id, self.tree.nodes[0].id)
    }
}

const MAX_EVENTS: usize = 256;
fn enqueue(hub: &mut Hub, e: Ev) {
    if hub.events.len() >= MAX_EVENTS {
        hub.events.drain(..MAX_EVENTS / 2);
    }
    hub.events.push(e);
}
pub fn announce(message: &str, urgent: bool) {
    if !listening() {
        return;
    }
    let mut hub = hub();
    let at = hub.windows.first().map_or(Ref::App, Win::root);
    enqueue(&mut hub, Ev::object(at, "Announcement", "", if urgent { 2 } else { 1 }, V::S(message.into())));
    poke();
}
pub fn publish(tree: Option<Tree>, origin: (i32, i32), active: bool) {
    let next = tree.and_then(|t| Win::build(t, origin, active));
    let mut hub = hub();
    update(&mut hub, next);
    if !hub.events.is_empty() {
        poke();
    }
}

fn selection(n: &Node) -> (i32, i32) {
    let text = n.value.as_deref().unwrap_or_default();
    let offset = |byte: usize| text[..text.floor_char_boundary(byte.min(text.len()))].chars().count() as i32;
    if let Some(s) = n.text_selection {
        (offset(s.anchor_byte), offset(s.caret_byte))
    } else {
        let end = offset(text.len());
        (end, end)
    }
}

fn edit_events(hub: &mut Hub, at: &Ref, before: &Node, after: &Node) {
    let old = before.value.as_deref().unwrap_or_default();
    let new = after.value.as_deref().unwrap_or_default();
    if old != new {
        let prefix: usize = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum();
        let start = old[..prefix].chars().count() as i32;
        let old = &old[prefix..];
        let new = &new[prefix..];
        let suffix: usize = old.chars().rev().zip(new.chars().rev()).take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum();
        for (detail, text) in [("delete", old), ("insert", new)] {
            let change = &text[..text.len() - suffix];
            if !change.is_empty() {
                let mut event = Ev::object(at.clone(), "TextChanged", detail, start, V::S(change.into()));
                event.d2 = change.chars().count() as i32;
                enqueue(hub, event);
            }
        }
    }
    let (a, b) = selection(before);
    let (c, d) = selection(after);
    if (a != b || c != d) && (a.min(b), a.max(b)) != (c.min(d), c.max(d)) {
        enqueue(hub, Ev::object(at.clone(), "TextSelectionChanged", "", 0, V::I(0)));
    }
    if b != d {
        enqueue(hub, Ev::object(at.clone(), "TextCaretMoved", "", d, V::I(0)));
    }
}

fn checked(n: &Node) -> Option<bool> {
    match n.mark {
        Some(Mark::Toggle(on) | Mark::Choice(on)) => Some(on),
        None if n.role == Role::ToggleButton => n.selected,
        None => None,
    }
}

fn selection_state(n: &Node) -> Option<bool> {
    n.selected.filter(|_| n.role != Role::ToggleButton)
}

fn description(n: &Node) -> String {
    let value = n.value.as_deref().filter(|value| n.role != Role::Edit && !value.is_empty() && n.help.as_deref() != Some(value));
    value.into_iter().chain(n.help.as_deref()).collect::<Vec<_>>().join(" · ")
}

fn children_changed(hub: &mut Hub, previous: &Win, next: &Win, before: usize, after: usize) {
    let parent = Ref::Node(previous.id, previous.tree.nodes[before].id);
    for (index, &k) in previous.children[before].iter().enumerate().rev() {
        let child = previous.tree.nodes[k].id;
        if next.index.get(&child).is_none_or(|&new| next.parents[new] != after) {
            enqueue(hub, Ev::object(parent.clone(), "ChildrenChanged", "remove", index as i32, V::Ref(Ref::Node(previous.id, child))));
        }
    }
    for (index, &k) in next.children[after].iter().enumerate() {
        let child = next.tree.nodes[k].id;
        if previous.index.get(&child).is_none_or(|&old| previous.parents[old] != before) {
            enqueue(hub, Ev::object(parent.clone(), "ChildrenChanged", "add", index as i32, V::Ref(Ref::Node(next.id, child))));
        }
    }
}

fn update(hub: &mut Hub, next: Option<Win>) {
    let old = hub.windows.pop();
    if old.as_ref().map(Win::root) != next.as_ref().map(Win::root) {
        if let Some(w) = &old {
            enqueue(hub, Ev::object(Ref::App, "ChildrenChanged", "remove", 0, V::Ref(w.root())));
        }
        if let Some(w) = &next {
            enqueue(hub, Ev::object(Ref::App, "ChildrenChanged", "add", 0, V::Ref(w.root())));
        }
    }
    let prev = old.as_ref().and_then(|w| w.tree.focus);
    let focus = next.as_ref().and_then(|w| w.tree.focus);
    let was_active = old.as_ref().is_some_and(|w| w.active);
    if let Some(w) = &next {
        if w.active != was_active {
            enqueue(hub, state_event(w.root(), "active", w.active));
            let member = if w.active { "Activate" } else { "Deactivate" };
            enqueue(hub, Ev { at: w.root(), iface: WINDOW_EVENTS, member, detail: "", d1: 0, d2: 0, any: V::S(w.tree.nodes[0].name.clone()) });
        }
    }
    if let (Some(a), Some(b)) = (&old, &next) {
        for (index, n) in b.tree.nodes.iter().enumerate() {
            let at = Ref::Node(1, n.id);
            let Some(&k) = a.index.get(&n.id) else { continue };
            children_changed(hub, a, b, k, index);
            let was = &a.tree.nodes[k];
            if was.name != n.name {
                enqueue(hub, Ev::object(at.clone(), "PropertyChange", "accessible-name", 0, V::S(n.name.clone())));
            }
            if n.role == Role::Edit && (was.value != n.value || was.text_selection != n.text_selection) {
                edit_events(hub, &at, was, n);
            }
            let spoken = description(n);
            if description(was) != spoken {
                enqueue(hub, Ev::object(at.clone(), "PropertyChange", "accessible-description", 0, V::S(spoken)));
            }
            for (name, old, new) in
                [("selected", selection_state(was), selection_state(n)), ("checked", checked(was), checked(n)), ("expanded", was.expanded, n.expanded), ("enabled", Some(was.enabled), Some(n.enabled)), ("editable", Some(!was.read_only), Some(!n.read_only))]
            {
                if old != new {
                    enqueue(hub, state_event(at.clone(), name, new == Some(true)));
                }
            }
        }
    }
    if prev != focus {
        if let Some(id) = prev {
            enqueue(hub, state_event(Ref::Node(1, id), "focused", false));
        }
        if let Some(id) = focus {
            enqueue(hub, state_event(Ref::Node(1, id), "focused", true));
            enqueue(hub, Ev { at: Ref::Node(1, id), iface: FOCUS_EVENTS, member: "Focus", detail: "", d1: 0, d2: 0, any: V::I(0) });
        }
    }
    hub.windows.extend(next);
}
fn role(t: &Tree, k: usize) -> (u32, &'static str) {
    let n = &t.nodes[k];
    match n.role {
        Role::Window => (23, "frame"),
        Role::Dialog => (16, "dialog"),
        Role::TabList => (38, "page tab list"),
        Role::Tab => (37, "page tab"),
        Role::Button => (43, "push button"),

        Role::ToggleButton => (62, "toggle button"),
        Role::Pane => (39, "panel"),
        Role::Heading => (83, "heading"),
        Role::Menu => (33, "menu"),
        Role::MenuItem => match n.mark {
            Some(Mark::Toggle(_)) => (8, "check menu item"),
            Some(Mark::Choice(_)) => (45, "radio menu item"),
            None => (35, "menu item"),
        },
        Role::ProgressBar => (42, "progress bar"),
        Role::Image => (27, "image"),
        Role::Splitter => (53, "split pane"),
        Role::Link => (88, "link"),
        Role::Edit => (79, "entry"),
        Role::Tree => (65, "tree"),
        Role::TreeItem => (91, "tree item"),
        Role::List => (31, "list"),
        Role::ListItem => (32, "list item"),
        Role::Text => (29, "label"),
        Role::Status => (54, "status bar"),
        Role::Alert => (2, "alert"),
    }
}

fn writable(n: &Node) -> bool {
    n.role == Role::Edit && n.enabled && !n.read_only
}
fn states(t: &Tree, k: usize, active: bool) -> [u32; 2] {
    let n = &t.nodes[k];
    let mut bits = 1u64 << 25 | 1 << 30;
    if k == 0 && active {
        bits |= 1 << 1;
    }
    if n.enabled {
        bits |= 1 << 8 | 1 << 24;
    }
    if n.focusable {
        bits |= 1 << 11;
    }
    if t.focus == Some(n.id) {
        bits |= 1 << 12;
    }
    if n.role == Role::Edit && !n.read_only {
        bits |= 1 << 7;
    }
    if let Some(on) = checked(n) {
        bits |= 1 << 41;
        if on {
            bits |= 1 << 4;
        }
    }
    if let Some(on) = selection_state(n) {
        bits |= 1 << 22;
        if on {
            bits |= 1 << 23;
        }
    }
    if let Some(on) = n.expanded {
        bits |= 1 << 9 | if on { 1 << 10 } else { 1 << 5 };
    }
    [bits as u32, (bits >> 32) as u32]
}
fn actions(role: Role) -> &'static [&'static str] {
    match role {
        Role::Button | Role::Link | Role::MenuItem => &["click"],
        Role::ToggleButton => &["toggle"],
        Role::Tab | Role::TreeItem | Role::ListItem => &["activate"],
        _ => &[],
    }
}
fn interfaces(role: Role) -> Vec<&'static str> {
    let mut result = vec![ACCESSIBLE, COMPONENT];
    if !actions(role).is_empty() {
        result.push(ACTION);
    }
    if matches!(role, Role::Edit | Role::Text | Role::Heading | Role::Status | Role::Alert) {
        result.push(TEXT);
    }
    if role == Role::Edit {
        result.push(EDITABLE);
    }
    result
}
struct View<'h> {
    hub: &'h Hub,
    win: &'h Win,
    k: usize,
}

impl<'h> View<'h> {
    fn tree(&self) -> &'h Tree {
        &self.win.tree
    }

    fn node(&self) -> &'h Node {
        &self.win.tree.nodes[self.k]
    }

    fn at(&self, k: usize) -> Ref {
        Ref::Node(self.win.id, self.tree().nodes[k].id)
    }

    fn content(&self) -> &'h str {
        let n = self.node();
        if n.role == Role::Edit {
            n.value.as_deref().unwrap_or_default()
        } else {
            &n.name
        }
    }

    fn offset(&self, coord: i64) -> (f32, f32) {
        match coord {
            1 => (0.0, 0.0),
            2 if self.k != 0 => {
                let p = self.tree().nodes[self.win.parents[self.k]].bounds;
                (-p.x, -p.y)
            }
            _ => (self.win.origin.0 as f32, self.win.origin.1 as f32),
        }
    }

    fn rect(&self, coord: i64) -> [i32; 4] {
        let b = self.node().bounds;
        let (dx, dy) = self.offset(coord);
        [(b.x + dx) as i32, (b.y + dy) as i32, b.w as i32, b.h as i32]
    }

    fn local(&self, args: &[Arg]) -> (f32, f32) {
        let (dx, dy) = self.offset(int(args.get(2)));
        (int(args.first()) as f32 - dx, int(args.get(1)) as f32 - dy)
    }

    fn hit(&self, x: f32, y: f32) -> Ref {
        let t = self.tree();
        if !self.node().bounds.contains(x, y) {
            return Ref::Null;
        }
        let mut k = self.k;
        while let Some(&c) = self.win.children[k].iter().rev().find(|&&c| t.nodes[c].bounds.contains(x, y)) {
            k = c;
        }
        self.at(k)
    }
}

fn locate<'h>(hub: &'h Hub, r: &Ref) -> Option<View<'h>> {
    let Ref::Node(w, id) = r else { return None };
    let win = hub.windows.iter().find(|x| x.id == *w)?;
    Some(View { hub, win, k: *win.index.get(id)? })
}

struct Info {
    name: String,
    description: String,
    help: String,
    id: String,
    parent: Ref,
    children: Vec<Ref>,
    index: i32,
    role: (u32, &'static str),
    states: [u32; 2],
    attrs: Vec<(String, String)>,
    interfaces: Vec<&'static str>,
}

fn app_info(hub: &Hub, parent: &Ref) -> Info {
    Info {
        name: TOOLKIT.into(),
        description: String::new(),
        help: String::new(),
        id: String::new(),
        parent: parent.clone(),
        children: hub.windows.iter().map(|w| w.root()).collect(),
        index: -1,
        role: ROLE_APPLICATION,
        states: [0, 0],
        attrs: vec![("toolkit".into(), TOOLKIT.into())],
        interfaces: vec![ACCESSIBLE, APPLICATION],
    }
}

fn node_info(v: View) -> Info {
    let (t, n) = (v.tree(), v.node());
    let index = if v.k == 0 { v.hub.windows.iter().position(|w| w.id == v.win.id) } else { v.win.children[v.win.parents[v.k]].iter().position(|&c| c == v.k) };
    let mut attrs = vec![("toolkit".to_owned(), TOOLKIT.to_owned())];
    if let Some(position) = n.position {
        attrs.extend([("posinset".to_owned(), (position.index + 1).to_string()), ("setsize".to_owned(), position.size.to_string())]);
    }
    Info {
        name: n.name.clone(),
        description: description(n),
        help: n.help.clone().unwrap_or_default(),
        id: format!("{:x}", n.id),
        parent: if v.k == 0 { Ref::App } else { v.at(v.win.parents[v.k]) },
        children: v.win.children[v.k].iter().map(|&c| v.at(c)).collect(),
        index: index.map_or(-1, |i| i as i32),
        role: role(t, v.k),
        states: states(t, v.k, v.win.active),
        attrs,
        interfaces: interfaces(n.role),
    }
}

type Reply = Result<Vec<V>, &'static str>;

struct Answer<'a> {
    hub: &'a Hub,
    parent: &'a Ref,
    app_id: &'a mut i32,
    act: &'a dyn Fn(WindowId, Event),
}

impl Answer<'_> {
    fn info(&self, at: &Ref) -> Option<Info> {
        match at {
            Ref::App => Some(app_info(self.hub, self.parent)),
            _ => locate(self.hub, at).map(node_info),
        }
    }

    fn call(&mut self, path: &str, iface: &str, member: &str, args: &[Arg]) -> Reply {
        if iface == CACHE && member == "GetItems" {
            return Ok(vec![V::Empty(CACHE_ITEM)]);
        }
        let at = Ref::parse(path).ok_or(UNKNOWN_OBJECT)?;
        let info = self.info(&at).ok_or(UNKNOWN_OBJECT)?;
        if iface == PROPERTIES {
            let target = word(args.first());
            return match member {
                "Get" => self.prop(&at, &info, target, word(args.get(1))).map(|v| vec![V::Var(Box::new(v))]).ok_or(UNKNOWN_PROPERTY),
                "GetAll" => Ok(vec![V::Props(PROPS.iter().filter(|(i, _)| *i == target).filter_map(|(_, p)| Some((p.to_string(), self.prop(&at, &info, target, p)?))).collect())]),
                "Set" if at == Ref::App && target == APPLICATION && word(args.get(1)) == "Id" => {
                    *self.app_id = int(args.get(2)) as i32;
                    Ok(Vec::new())
                }
                _ => Err(UNKNOWN_METHOD),
            };
        }
        if iface == ACCESSIBLE {
            return accessible(&info, member, args);
        }
        if iface == APPLICATION && member == "GetLocale" {
            return Ok(vec![V::S(String::new())]);
        }
        let v = locate(self.hub, &at).ok_or(UNKNOWN_METHOD)?;
        node_call(v, iface, member, args, self.act)
    }

    fn prop(&self, at: &Ref, info: &Info, iface: &str, name: &str) -> Option<V> {
        if !info.interfaces.contains(&iface) {
            return None;
        }
        let view = locate(self.hub, at);
        Some(match (iface, name) {
            (ACCESSIBLE, "Name") => V::S(info.name.clone()),
            (ACCESSIBLE, "Description") => V::S(info.description.clone()),
            (ACCESSIBLE, "Parent") => V::Ref(info.parent.clone()),
            (ACCESSIBLE, "ChildCount") => V::I(info.children.len() as i32),
            (ACCESSIBLE, "Locale") => V::S(String::new()),
            (ACCESSIBLE, "AccessibleId") => V::S(info.id.clone()),
            (ACCESSIBLE, "HelpText") => V::S(info.help.clone()),
            (APPLICATION, "ToolkitName") => V::S(TOOLKIT.into()),
            (APPLICATION, "Version") => V::S(env!("CARGO_PKG_VERSION").into()),
            (APPLICATION, "AtspiVersion") => V::S("2.1".into()),
            (APPLICATION, "Id") => V::I(*self.app_id),
            (ACTION, "NActions") => V::I(actions(view?.node().role).len() as i32),
            (TEXT, "CharacterCount") => V::I(view?.content().chars().count() as i32),
            (TEXT, "CaretOffset") => {
                let v = view?;
                V::I(if v.node().role == Role::Edit { selection(v.node()).1 } else { 0 })
            }
            _ => return None,
        })
    }
}

fn accessible(info: &Info, member: &str, args: &[Arg]) -> Reply {
    let child = || usize::try_from(int(args.first())).ok().and_then(|i| info.children.get(i).cloned()).unwrap_or(Ref::Null);
    Ok(vec![match member {
        "GetChildAtIndex" => V::Ref(child()),
        "GetChildren" => V::Refs(info.children.clone()),
        "GetIndexInParent" => V::I(info.index),
        "GetRelationSet" => V::Empty("(ua(so))"),
        "GetRole" => V::U(info.role.0),
        "GetRoleName" | "GetLocalizedRoleName" => V::S(info.role.1.into()),
        "GetState" => V::Words(info.states),
        "GetAttributes" => V::Dict(info.attrs.clone()),
        "GetApplication" => V::Ref(Ref::App),
        "GetInterfaces" => V::Strs(info.interfaces.iter().map(|s| s.to_string()).collect()),
        _ => return Err(UNKNOWN_METHOD),
    }])
}

fn node_call(v: View, iface: &str, member: &str, args: &[Arg], act: &dyn Fn(WindowId, Event)) -> Reply {
    let n = v.node();
    let first = int(args.first());
    let acts = actions(n.role);
    let action = args.first().and_then(|a| if let Arg::I(i) = a { Some(*i) } else { None }).and_then(|i| usize::try_from(i).ok()).and_then(|i| acts.get(i).copied());
    let content = v.content();
    let whole = || vec![V::S(content.into()), V::I(0), V::I(content.chars().count() as i32)];
    Ok(match (iface, member) {
        (COMPONENT, "GetExtents") => vec![V::Tuple(v.rect(first).map(V::I).to_vec())],
        (COMPONENT, "GetPosition") => v.rect(first)[..2].iter().map(|&p| V::I(p)).collect(),
        (COMPONENT, "GetSize") => v.rect(1)[2..].iter().map(|&p| V::I(p)).collect(),
        (COMPONENT, "Contains") => {
            let (x, y) = v.local(args);
            vec![V::B(n.bounds.contains(x, y))]
        }
        (COMPONENT, "GetAccessibleAtPoint") => {
            let (x, y) = v.local(args);
            vec![V::Ref(v.hit(x, y))]
        }

        (COMPONENT, "ScrollTo" | "ScrollToPoint") => {
            act(v.win.id, Event::A11yReveal(n.id));
            vec![V::B(true)]
        }
        (COMPONENT, "GrabFocus") => {
            let ok = n.focusable && n.enabled;
            if ok {
                act(v.win.id, Event::A11yFocus(n.id));
            }
            vec![V::B(ok)]
        }
        (EDITABLE, "SetTextContents") if n.role == Role::Edit => {
            let ok = writable(n) && matches!(args.first(), Some(Arg::S(_)));
            if ok {
                act(v.win.id, Event::A11ySetValue { id: n.id, value: word(args.first()).into() });
            }
            vec![V::B(ok)]
        }
        (COMPONENT, "GetLayer") => vec![V::U(if v.k == 0 { LAYER_WINDOW } else { LAYER_WIDGET })],
        (COMPONENT, "GetMDIZOrder") => vec![V::N(0)],
        (COMPONENT, "GetAlpha") => vec![V::D(1.0)],
        (ACTION, "GetName" | "GetLocalizedName") => vec![V::S(action.unwrap_or_default().into())],
        (ACTION, "GetDescription" | "GetKeyBinding") => vec![V::S(String::new())],
        (ACTION, "GetActions") => vec![V::Actions(acts.iter().map(|a| ((*a).into(), String::new(), String::new())).collect())],
        (ACTION, "DoAction") => {
            let ok = n.enabled && action.is_some();
            if ok {
                act(v.win.id, Event::A11yInvoke(n.id));
            }
            vec![V::B(ok)]
        }
        (TEXT, "GetText") => {
            let end = usize::try_from(int(args.get(1))).unwrap_or(content.len()).min(content.len());
            let start = usize::try_from(first).unwrap_or(0).min(end);
            vec![V::S(content.chars().skip(start).take(end - start).collect())]
        }
        (TEXT, "GetCharacterAtOffset") => vec![V::I(usize::try_from(first).ok().and_then(|i| content.chars().nth(i)).map_or(0, |c| c as i32))],
        (TEXT, "GetTextAtOffset" | "GetStringAtOffset") if int(args.get(1)) == 0 => {
            let index = usize::try_from(first).unwrap_or_default();
            let value = content.chars().nth(index);
            let start = if value.is_some() { index as i32 } else { content.chars().count() as i32 };
            vec![V::S(value.map_or_else(String::new, |c| c.to_string())), V::I(start), V::I(start + i32::from(value.is_some()))]
        }
        (TEXT, "GetTextAtOffset" | "GetStringAtOffset") => whole(),
        (TEXT, "GetAttributes" | "GetAttributeRun") => vec![V::Dict(Vec::new()), V::I(0), V::I(content.chars().count() as i32)],
        (TEXT, "GetNSelections") => {
            let (anchor, caret) = selection(n);
            vec![V::I(i32::from(anchor != caret))]
        }
        (TEXT, "GetSelection") => {
            let (anchor, caret) = selection(n);
            let (start, end) = if first == 0 && anchor != caret { (anchor.min(caret), anchor.max(caret)) } else { (-1, -1) };
            vec![V::I(start), V::I(end)]
        }
        (TEXT, "GetDefaultAttributes") => vec![V::Dict(Vec::new())],
        _ => return Err(UNKNOWN_METHOD),
    })
}

unsafe fn get<T: Default>(api: &Api, it: &mut Iter) -> T {
    let mut v = T::default();
    (api.iter_basic)(it, (&mut v as *mut T).cast());
    v
}

unsafe fn read(api: &Api, it: &mut Iter) -> Vec<Arg> {
    let mut out = Vec::new();
    loop {
        let t = (api.iter_type)(it);
        if t == 0 {
            return out;
        }
        out.push(match t as u8 {
            b's' | b'o' | b'g' => Arg::S(text(get::<usize>(api, it) as *const c_char)),
            b'i' => Arg::I(get::<i32>(api, it).into()),
            b'h' => Arg::UnixFd,
            b'u' | b'b' => Arg::I(get::<u32>(api, it).into()),
            b'n' => Arg::I(get::<i16>(api, it).into()),
            b'q' => Arg::I(get::<u16>(api, it).into()),
            b'y' => Arg::I(get::<u8>(api, it).into()),
            b'x' | b't' => Arg::I(get::<i64>(api, it)),
            b'd' => Arg::D(get::<f64>(api, it)),
            _ => {
                let mut sub = Iter::new();
                (api.iter_recurse)(it, &mut sub);
                Arg::L(read(api, &mut sub))
            }
        });
        if (api.iter_next)(it) == 0 {
            return out;
        }
    }
}

pub(crate) unsafe fn args(api: &Api, msg: *mut c_void) -> Vec<Arg> {
    let mut it = Iter::new();
    if (api.iter_init)(msg, &mut it) == 0 {
        return Vec::new();
    }
    read(api, &mut it)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refusal {
    Missing,
    Failed,
}

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap_or_default()
}

struct Conn<'a> {
    api: &'a Api,
    raw: *mut c_void,
    me: String,
}

impl<'a> Conn<'a> {
    fn open(api: &'a Api, address: &str) -> Option<Self> {
        let address = CString::new(address).ok()?;
        let mut err = dbus::Error::new();
        // SAFETY: The private connection and its D-Bus objects remain live for these calls.
        unsafe {
            (api.error_init)(&mut err);
            let raw = (api.open_private)(address.as_ptr(), &mut err);
            let mut conn = (!raw.is_null()).then(|| Conn { api, raw, me: String::new() });
            if !raw.is_null() {
                (api.set_exit)(raw, 0);
            }
            if conn.as_ref().is_some_and(|c| (api.register)(c.raw, &mut err) != 0) {
                if let Some(c) = &mut conn {
                    c.me = text((api.unique_name)(raw));
                }
                return conn;
            }
            (api.error_free)(&mut err);
            None
        }
    }

    fn fd(&self) -> c_int {
        let mut fd = -1;
        // SAFETY: The private connection and its D-Bus objects remain live for these calls.
        unsafe { (self.api.unix_fd)(self.raw, &mut fd) };
        fd
    }

    fn pending(&self) -> bool {
        // SAFETY: The private connection and its D-Bus objects remain live for these calls.
        unsafe { (self.api.dispatch_status)(self.raw) == DATA_REMAINS }
    }

    unsafe fn send(&self, msg: *mut c_void, values: &[V]) {
        if let Some(msg) = dbus::Message::encode(self.api, msg, &self.me, values) {
            (self.api.send)(self.raw, msg.as_ptr(), std::ptr::null_mut());
        } else {
            eprintln!("cannot encode AT-SPI message");
        }
    }

    fn call(&self, dest: &str, path: &str, iface: &str, member: &str, values: &[V]) -> Option<Vec<Arg>> {
        self.request(dest, path, iface, member, values).ok()
    }

    fn request(&self, dest: &str, path: &str, iface: &str, member: &str, values: &[V]) -> Result<Vec<Arg>, Refusal> {
        let api = self.api;
        // SAFETY: The private connection and its D-Bus objects remain live for these calls.
        unsafe {
            let msg = (api.new_method_call)(cstr(dest).as_ptr(), cstr(path).as_ptr(), cstr(iface).as_ptr(), cstr(member).as_ptr());
            let msg = dbus::Message::encode(api, msg, &self.me, values).ok_or(Refusal::Failed)?;
            let mut err = dbus::Error::new();
            (api.error_init)(&mut err);
            let reply = (api.call)(self.raw, msg.as_ptr(), CALL_TIMEOUT_MS, &mut err);
            drop(msg);
            if reply.is_null() {
                let refusal = if err.service_missing() { Refusal::Missing } else { Refusal::Failed };
                (api.error_free)(&mut err);
                return Err(refusal);
            }
            let out = args(api, reply);
            (api.unref)(reply);
            Ok(out)
        }
    }

    fn add_match(&self, rule: &str) {
        let mut err = dbus::Error::new();
        // SAFETY: The private connection and its D-Bus objects remain live for these calls.
        unsafe {
            (self.api.error_init)(&mut err);
            (self.api.add_match)(self.raw, cstr(rule).as_ptr(), &mut err);
            (self.api.error_free)(&mut err);
        }
    }

    fn drain(&self, mut each: impl FnMut(*mut c_void)) -> bool {
        // SAFETY: The private connection and its D-Bus objects remain live for these calls.
        unsafe {
            if (self.api.read_write)(self.raw, 0) == 0 {
                return false;
            }
            loop {
                let msg = (self.api.pop)(self.raw);
                if msg.is_null() {
                    return true;
                }
                each(msg);
                (self.api.unref)(msg);
            }
        }
    }

    fn emit(&self, e: &Ev) {
        // SAFETY: The private connection and its D-Bus objects remain live for these calls.
        unsafe {
            let msg = (self.api.new_signal)(cstr(&e.at.path()).as_ptr(), cstr(e.iface).as_ptr(), cstr(e.member).as_ptr());
            self.send(msg, &[V::S(e.detail.into()), V::I(e.d1), V::I(e.d2), V::Var(Box::new(e.any.clone())), V::Props(Vec::new())]);
        }
    }

    fn flush(&self) {
        // SAFETY: The private connection and its D-Bus objects remain live for these calls.
        unsafe { (self.api.flush)(self.raw) };
    }
}

impl Drop for Conn<'_> {
    fn drop(&mut self) {
        // SAFETY: The private connection and its D-Bus objects remain live for these calls.
        unsafe {
            (self.api.close)(self.raw);
            (self.api.release)(self.raw);
        }
    }
}

struct Bridge<'a> {
    conn: Conn<'a>,
    parent: Ref,
    app_id: i32,
}

impl<'a> Bridge<'a> {
    fn connect(api: &'a Api, session: &Conn) -> Option<Self> {
        let reply = session.call(BUS_NAME, BUS_PATH, BUS_NAME, "GetAddress", &[])?;
        let conn = Conn::open(api, word(reply.first()))?;
        let reply = conn.call(REGISTRY, ROOT_PATH, "org.a11y.atspi.Socket", "Embed", &[V::Ref(Ref::App)])?;
        let parent = match reply.first() {
            Some(Arg::L(p)) => match p.as_slice() {
                [Arg::S(bus), Arg::S(path)] => Ref::Other(bus.clone(), path.clone()),
                _ => Ref::Null,
            },
            _ => Ref::Null,
        };
        Some(Bridge { conn, parent, app_id: 0 })
    }

    fn pump(&mut self, act: &dyn Fn(WindowId, Event)) -> bool {
        let Bridge { conn, parent, app_id } = self;
        let api = conn.api;
        // SAFETY: The private connection and its D-Bus objects remain live for these calls.
        let alive = conn.drain(|msg| unsafe {
            if (api.msg_type)(msg) != TYPE_METHOD_CALL {
                return;
            }
            let (path, iface, member) = (text((api.path)(msg)), text((api.interface)(msg)), text((api.member)(msg)));
            let args = args(api, msg);
            let reply = Answer { hub: &hub(), parent: &*parent, app_id: &mut *app_id, act }.call(&path, &iface, &member, &args);
            match reply {
                Ok(values) => {
                    let r = (api.new_return)(msg);
                    conn.send(r, &values);
                }
                Err(name) => conn.send((api.new_error)(msg, cstr(name).as_ptr(), cstr(&format!("{iface}.{member}")).as_ptr()), &[]),
            }
        });
        let events = std::mem::take(&mut hub().events);
        for e in &events {
            conn.emit(e);
        }
        conn.flush();
        alive
    }
}

fn status(session: &Conn) -> Option<bool> {
    let reply = session.call(BUS_NAME, BUS_PATH, PROPERTIES, "GetAll", &[V::S("org.a11y.Status".into())])?;
    let Some(Arg::L(entries)) = reply.first() else { return Some(false) };
    Some(entries.iter().any(|e| matches!(e, Arg::L(kv) if matches!(kv.as_slice(), [Arg::S(k), v] if (k == "IsEnabled" || k == "ScreenReaderEnabled") && int(Some(v)) != 0))))
}

fn forget() {
    LISTENING.store(false, Ordering::Release);
    let mut hub = hub();
    hub.windows.clear();
    hub.events.clear();
}

fn watch(fd: c_int) -> libc::pollfd {
    libc::pollfd { fd, events: libc::POLLIN, revents: 0 }
}

static STOP: AtomicBool = AtomicBool::new(false);
pub struct Desktop;
impl Drop for Desktop {
    fn drop(&mut self) {
        STOP.store(true, Ordering::Release);
        let _guard = hub();
        poke();
    }
}
pub fn start(post: impl Fn(Event) + Send + 'static) -> Option<Desktop> {
    let address = dbus::session_address()?;
    STOP.store(false, Ordering::Release);
    std::thread::Builder::new()
        .name("syntra-desktop".into())
        .spawn(move || {
            crate::input::load_mouse_settings();
            run(&address, &|| post(Event::Wake), &|_, event| post(event));
        })
        .map_err(|e| eprintln!("Desktop integration: {e}"))
        .ok()?;
    Some(Desktop)
}
pub(crate) fn run(address: &str, refresh: &dyn Fn(), act: &dyn Fn(WindowId, Event)) {
    let Some(api) = dbus::load() else { return };
    let Some(session) = Conn::open(api, address) else { return };
    session.add_match(STATUS_MATCH);

    let mut motion = portal::Motion::default();
    portal::settings(&session, &mut motion, &|event| act(1, event));
    let mut wanted = status(&session).unwrap_or(false);
    let mut pipe = [-1; 2];
    // SAFETY: The event descriptor and buffer remain valid during this system call.
    if unsafe { libc::pipe2(pipe.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return;
    }
    WAKE.store(pipe[1], Ordering::Release);
    let mut bridge: Option<Bridge> = None;
    while !STOP.load(Ordering::Acquire) {
        if wanted && bridge.is_none() {
            bridge = Bridge::connect(api, &session);
            wanted = bridge.is_some();
            if wanted {
                LISTENING.store(true, Ordering::Release);
                refresh();
            }
        }
        if !wanted && bridge.take().is_some() {
            forget();
        }
        let mut changed = false;

        // SAFETY: The private connection and its D-Bus objects remain live for these calls.
        let alive = session.drain(|msg| unsafe {
            if (api.msg_type)(msg) != TYPE_SIGNAL {
                return;
            }
            match text((api.member)(msg)).as_str() {
                "PropertiesChanged" => changed = true,
                "SettingChanged" => {
                    if let Some(event) = portal::change(&mut motion, &args(api, msg)) {
                        act(1, event)
                    }
                }
                _ => {}
            }
        });
        if !alive {
            break;
        }
        if changed {
            wanted = status(&session).unwrap_or(false);
            continue;
        }
        if bridge.as_mut().is_some_and(|b| !b.pump(act)) {
            bridge = None;
            wanted = false;
            forget();
            continue;
        }
        if session.pending() || bridge.as_ref().is_some_and(|b| b.conn.pending()) {
            continue;
        }
        let mut fds = vec![watch(session.fd()), watch(pipe[0])];
        fds.extend(bridge.as_ref().map(|b| watch(b.conn.fd())));
        // SAFETY: The descriptor array and nonblocking wake pipe are live on this thread.
        unsafe {
            libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1);
            let mut sink = [0u8; 64];
            while libc::read(pipe[0], sink.as_mut_ptr().cast(), sink.len()) > 0 {}
        }
    }

    {
        let _guard = hub();
        WAKE.store(-1, Ordering::Release);
    }
    drop(bridge);
    forget();
    // SAFETY: The pipe is no longer published and both ends belong to this thread.
    unsafe {
        libc::close(pipe[0]);
        libc::close(pipe[1]);
    }
}
#[cfg(test)]
mod tests;
