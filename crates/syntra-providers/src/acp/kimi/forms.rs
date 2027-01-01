use super::*;

const FIELDS: usize = 12;

fn choices(property: &Value) -> Vec<QuestionChoice> {
    let list = if property["type"] == "array" { &property["items"]["anyOf"] } else { &property["oneOf"] };
    items(list)
        .iter()
        .take(64)
        .filter_map(|choice| {
            let label = choice["title"].as_str().or_else(|| choice["const"].as_str()).filter(|label| !label.trim().is_empty())?;
            Some(QuestionChoice { label: label.to_owned(), description: field(choice, "description").to_owned() })
        })
        .collect()
}

pub(super) fn questions(params: &Value) -> Option<ApprovalSubject> {
    let schema = &params["requestedSchema"];
    let properties = schema["properties"].as_object()?;
    if params["mode"] != "form" || schema["type"] != "object" {
        return None;
    }
    let count = (0..=FIELDS).take_while(|i| properties.contains_key(&format!("q{i}"))).count();
    let others = (0..count).filter(|i| properties.contains_key(&format!("q{i}_other"))).count();
    if count == 0 || count > FIELDS || properties.len() != count + others {
        return None;
    }
    let message = field(params, "message");
    let lines = message.split('\n').collect::<Vec<_>>();
    let mut questions = Vec::with_capacity(count);
    for i in 0..count {
        let id = format!("q{i}");
        let property = &properties[&id];
        let title = field(property, "title");
        let text = if count == 1 {
            message
        } else if lines.len() == count {
            lines[i]
        } else {
            title
        };
        let text = if text.trim().is_empty() { title } else { text };
        let choices = choices(property);
        let free_text = choices.is_empty() || properties.contains_key(&format!("q{i}_other"));
        if text.trim().is_empty() || !matches!(field(property, "type"), "string" | "array") {
            return None;
        }
        let header = if title == text { String::new() } else { title.to_owned() };
        questions.push(Question { id, header, text: text.to_owned(), multiple: property["type"] == "array", choices, free_text, secret: false, optional: true });
    }
    Some(ApprovalSubject::Questions(questions))
}

pub(in crate::acp) fn reply(params: &Value, answers: &Answers) -> Option<Value> {
    let properties = params["requestedSchema"]["properties"].as_object()?;
    let mut content = serde_json::Map::new();
    for (id, selected) in &answers.0 {
        let property = properties.get(id)?;
        let offered = choices(property);
        let (picked, written): (Vec<_>, Vec<_>) = selected.iter().filter(|answer| !answer.trim().is_empty()).partition(|answer| offered.iter().any(|choice| choice.label == **answer));
        if selected.iter().any(|answer| answer.len() > 16 << 10) {
            return None;
        }
        let multiple = property["type"] == "array";
        if !multiple && picked.len() + written.len() > 1 {
            return None;
        }
        if multiple && !picked.is_empty() {
            content.insert(id.clone(), json!(picked));
        } else if let Some(answer) = picked.first() {
            content.insert(id.clone(), json!(answer));
        }
        if !written.is_empty() {
            let text = written.iter().map(|text| text.as_str()).collect::<Vec<_>>().join("\n");
            let other = format!("{id}_other");
            let key = if properties.contains_key(&other) { other } else { id.clone() };
            content.insert(key, json!(text));
        }
    }
    Some(json!({"action":"accept","content":content}))
}
