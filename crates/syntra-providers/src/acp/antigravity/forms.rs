use super::*;

pub(in crate::acp) fn sensitive(s: &str) -> bool {
    if s.contains("://") || syntra_core::command::credential_marker(s) {
        return true;
    }
    let lower: String = s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
    [
        "apikey",
        "accesstoken",
        "refreshtoken",
        "password",
        "passphrase",
        "privatekey",
        "clientsecret",
        "authorizationcode",
        "oauthcode",
        "verificationcode",
        "recoverycode",
        "creditcard",
        "cardnumber",
        "onetimecode",
        "парол",
        "кодподтверждения",
        "кодавторизации",
        "номеркарт",
        "токен",
        "ключapi",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn range(property: &Value, min: &str, max: &str, limit: u64) -> Option<(u64, u64)> {
    let lower = property.get(min).map_or(Some(0), Value::as_u64)?;
    let upper = property.get(max).map_or(Some(limit), Value::as_u64)?.min(limit);
    (lower <= upper && upper > 0).then_some((lower, upper))
}

fn number_bound(property: &Value, field: &str, default: f64) -> Option<f64> {
    let value = property.get(field).map_or(Some(default), Value::as_f64)?;
    (value.is_finite() && value.abs() <= 9_007_199_254_740_991.).then_some(value)
}

fn limits(property: &Value) -> Option<(f64, f64)> {
    let lower = number_bound(property, "minimum", -9_007_199_254_740_991.)?;
    let upper = number_bound(property, "maximum", 9_007_199_254_740_991.)?;
    (lower <= upper).then_some((lower, upper))
}

pub(in crate::acp) fn hint(property: &Value) -> Option<String> {
    if ["format", "const", "pattern", "multipleOf", "exclusiveMinimum", "exclusiveMaximum", "allOf", "not"].iter().any(|key| property.get(key).is_some()) {
        return None;
    }
    let (label, min, max) = match field(property, "type") {
        "integer" | "number" => {
            if ["enum", "oneOf", "anyOf"].iter().any(|key| property.get(key).is_some()) {
                return None;
            }
            limits(property)?;
            (if property["type"] == "integer" { phrase!("Integer", "Целое") } else { phrase!("Number", "Число") }, "minimum", "maximum")
        }
        "array" => {
            range(property, "minItems", "maxItems", 32)?;
            (phrase!("Number of choices:", "Вариантов:"), "minItems", "maxItems")
        }
        "string" => {
            range(property, "minLength", "maxLength", 16 << 10)?;
            if property.get("minLength").is_none() && property.get("maxLength").is_none() {
                return Some(String::new());
            }
            (phrase!("Number of characters:", "Символов:"), "minLength", "maxLength")
        }
        "boolean" => return Some(String::new()),
        _ => return None,
    };
    let limits = match (property.get(min), property.get(max)) {
        (Some(min), Some(max)) => format!(" {} {min} {} {max}", phrase!("from", "от"), phrase!("to", "до")),
        (Some(min), None) => format!(" {} {min}", phrase!("at least", "не меньше")),
        (None, Some(max)) => format!(" {} {max}", phrase!("at most", "не больше")),
        (None, None) if property["type"] == "array" => return Some(String::new()),
        (None, None) => String::new(),
    };
    Some(format!("\n{label}{limits}"))
}

pub(in crate::acp) fn number(property: &Value, text: &str) -> Option<Value> {
    let n: serde_json::Number = serde_json::from_str(text).ok()?;
    if property["type"] == "integer" && !n.is_i64() {
        return None;
    }
    let (min, max) = limits(property)?;
    (min..=max).contains(&n.as_f64()?).then_some(Value::Number(n))
}

pub(in crate::acp) fn validate(property: &Value, count: usize) -> Option<()> {
    let (lo, hi) = if property["type"] == "array" { range(property, "minItems", "maxItems", 32)? } else { range(property, "minLength", "maxLength", 16 << 10)? };
    (lo..=hi).contains(&(count as u64)).then_some(())
}
