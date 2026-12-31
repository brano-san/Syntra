use crate::render::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Window,
    Pane,
    TabList,
    Tab,
    Tree,
    TreeItem,
    Button,
    ToggleButton,
    Text,
    Heading,
    Edit,
    List,
    ListItem,
    Menu,
    MenuItem,
    Dialog,
    ProgressBar,
    Image,
    Link,
    Splitter,
    Status,
    Alert,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Toggle(bool),
    Choice(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetPosition {
    pub index: u32,
    pub size: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextSelection {
    pub anchor_byte: usize,
    pub caret_byte: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: u64,
    pub parent: Option<u64>,
    pub role: Role,
    pub name: String,
    pub value: Option<String>,
    pub text_selection: Option<TextSelection>,
    pub text_carets: Vec<(usize, Rect)>,
    pub help: Option<String>,
    pub show_help: bool,
    pub bounds: Rect,
    pub focusable: bool,
    pub enabled: bool,
    pub read_only: bool,
    pub selected: Option<bool>,
    pub mark: Option<Mark>,
    pub expanded: Option<bool>,
    pub position: Option<SetPosition>,
}

impl Node {
    pub fn tooltip(&self) -> Option<&str> {
        self.help.as_deref().filter(|s| self.show_help && !s.trim().is_empty())
    }

    pub fn new(id: u64, parent: Option<u64>, role: Role, name: impl Into<String>, bounds: Rect) -> Self {
        Self { id, parent, role, name: name.into(), value: None, text_selection: None, text_carets: Vec::new(), help: None, show_help: false, bounds, focusable: false, enabled: true, read_only: false, selected: None, mark: None, expanded: None, position: None }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub focus: Option<u64>,
}
