use super::*;
use syntra_core::{
    event::{Question, QuestionChoice},
    target::Target,
};

pub(super) struct Message {
    pub id: Option<String>,
    pub text: String,
    pub files: Vec<Attachment>,
    pub images: Vec<ImageSource>,
}

pub(super) fn typed(origin: &Value) -> bool {
    match field(origin, "kind") {
        None | Some("user") => true,
        Some("skill_activation" | "plugin_command") => origin["trigger"] == "user-slash",
        _ => false,
    }
}

pub(super) fn weight(image: &ImageSource) -> usize {
    match image {
        ImageSource::Encoded { bytes, .. } => bytes.len() + 64,
        ImageSource::Remote(url) => url.len(),
        _ => 0,
    }
}

pub(super) fn picture(part: &Value) -> Option<ImageSource> {
    if part["type"] != "image_url" {
        return None;
    }
    let url = [&part["imageUrl"], &part["image_url"]].into_iter().find_map(|v| field(v, "url").or_else(|| v.as_str()))?;
    if url.starts_with("data:") {
        return crate::images::encoded(url, "image/png");
    }
    media(url).map(|_| ImageSource::Remote(url.to_owned()))
}

fn shown(content: &Value) -> impl Iterator<Item = &str> {
    let hidden = |part: &Value| matches!(field(&part["meta"], "source"), Some("skill activation" | "user prompt submit hook"));
    content.as_array().into_iter().flatten().filter(move |part| part["type"] == "text" && !hidden(part)).filter_map(|part| field(part, "text"))
}

pub(super) fn text(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.to_owned();
    }
    let mut output = String::new();
    for part in shown(content) {
        if !output.is_empty() && !output.ends_with(char::is_whitespace) && !part.starts_with(char::is_whitespace) {
            output.push('\n');
        }
        output.push_str(part);
    }
    output
}

fn slash(name: &str, args: Option<&str>) -> String {
    match args.map(str::trim).filter(|args| !args.is_empty()) {
        Some(args) => format!("/{name} {args}"),
        None => format!("/{name}"),
    }
}

fn command(origin: &Value, content: &Value) -> Option<String> {
    if origin["kind"] == "plugin_command" {
        return Some(slash(&format!("{}:{}", field(origin, "pluginId")?, field(origin, "commandName")?), field(origin, "commandArgs")));
    }
    if origin["kind"] != "skill_activation" {
        return None;
    }
    let skill = field(origin, "skillName")?;
    let name = if origin["skillSource"] == "builtin" { skill.to_owned() } else { format!("skill:{skill}") };
    let command = slash(&name, field(origin, "skillArgs"));
    let loaded = content[0]["type"] == "text" && content[0]["meta"]["source"] != "user prompt submit hook";
    let typed = shown(content).skip(usize::from(loaded && content[0]["meta"]["source"] != "skill activation")).collect::<String>();
    let typed = typed.trim();
    if typed.is_empty() {
        return Some(command);
    }
    let first = typed.split_whitespace().next().and_then(|word| word.strip_prefix('/'));
    Some(if first == Some(name.as_str()) || first == Some(skill) { typed.to_owned() } else { format!("{command} {typed}") })
}

fn tagged(text: &str, tag: &str) -> Option<String> {
    let inner = text.split_once(&format!("<{tag}>"))?.1.split_once(&format!("</{tag}>"))?.0;
    Some(inner.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&"))
}

fn shell(origin: &Value, text: &str) -> String {
    if origin["phase"] != "output" {
        return format!("$ {}", tagged(text, "bash-input").as_deref().unwrap_or(text).trim());
    }
    let output = ["bash-stdout", "bash-stderr"].into_iter().filter_map(|tag| tagged(text, tag)).map(|s| s.trim_end().to_owned()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
    if output.is_empty() {
        return output;
    }
    let fence = "`".repeat(output.split(|c| c != '`').map(str::len).max().unwrap_or_default().max(2) + 1);
    format!("{fence}\n{output}\n{fence}")
}

impl Message {
    pub fn read(m: &Value, id: Option<String>, briefing: bool, target: &Target, warnings: &mut u32) -> Option<Self> {
        let (origin, content) = (&m["origin"], &m["content"]);
        if origin["kind"] == "shell_command" {
            let text = shell(origin, &text(content));
            return (!text.trim().is_empty()).then(|| Self { id, text: visible(&text, warnings), files: Vec::new(), images: Vec::new() });
        }
        if !briefing && !typed(origin) {
            return None;
        }
        let parts = content.as_array().map(Vec::as_slice).unwrap_or_default();
        let images: Vec<_> = parts.iter().filter_map(picture).take(IMAGES).collect();
        *warnings = warnings.saturating_add(parts.iter().filter(|part| part["type"] == "image_url").count().saturating_sub(images.len()) as u32);
        let files: Vec<_> = origin["attachments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|file| {
                let path = field(file, "path").filter(|path| path.len() <= 4096 && !path.contains("://") && !path.chars().any(char::is_control))?;
                let media_type = short(field(file, "mediaType").unwrap_or("application/octet-stream"), 128);
                Some(Attachment { source: TargetPath { target: target.clone(), path: path.into() }, image: media_type.starts_with("image/"), media_type })
            })
            .take(64)
            .collect();
        let mut text = visible(&command(origin, content).unwrap_or_else(|| text(content)), warnings);
        if text.trim().is_empty() {
            if images.is_empty() && files.is_empty() {
                return None;
            }
            text = if images.is_empty() { String::new() } else { phrase!("[Image]", "[Изображение]").into() };
        }
        Some(Self { id, text, files, images })
    }

    pub fn weight(&self) -> usize {
        self.text.len() + self.images.iter().map(weight).sum::<usize>() + self.files.len() * 128 + 64
    }
}

pub(super) fn questions(v: &Value, warnings: &mut u32) -> Vec<Question> {
    let mut read = |v: &Value, key: &str| visible(&tools::capped(field(v, key).unwrap_or_default(), 4096), warnings);
    let mut questions = Vec::new();
    for item in v.as_array().into_iter().flatten().take(QUESTIONS) {
        let text = read(item, "question");
        if text.trim().is_empty() {
            continue;
        }
        let choices = item["options"].as_array().into_iter().flatten().take(64).map(|choice| QuestionChoice { label: read(choice, "label"), description: read(choice, "description") }).filter(|choice| !choice.label.is_empty()).collect();
        let header = Some(read(item, "header")).filter(|header| *header != text).unwrap_or_default();
        questions.push(Question { id: format!("q{}", questions.len()), header, text, choices, multiple: item["multi_select"] == true || item["multiSelect"] == true, free_text: true, secret: false, optional: true });
    }
    questions
}

pub(super) fn answers(questions: &[Question], given: &Value, warnings: &mut u32) -> Option<Answers> {
    let mut answers = Answers::default();
    for question in questions {
        let value = &given[question.text.as_str()];
        let values: Vec<_> = match value {
            Value::String(text) => {
                let parts: Vec<_> = text.split(", ").collect();
                let listed = question.multiple && parts.iter().all(|part| question.choices.iter().any(|choice| choice.label == *part));
                if listed {
                    parts.into_iter().map(str::to_owned).collect()
                } else {
                    vec![visible(text, warnings)]
                }
            }
            Value::Array(list) => list.iter().filter_map(Value::as_str).map(|text| visible(text, warnings)).collect(),
            _ => Vec::new(),
        };
        if !values.is_empty() {
            answers.0.insert(question.id.clone(), values);
        }
    }
    (!answers.0.is_empty()).then_some(answers)
}
