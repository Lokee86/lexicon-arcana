use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{Error, Result};

pub const TOOLSET_VERSION: &str = "0.1.0";

#[derive(Debug, Deserialize)]
pub struct Operation {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub(crate) handler: Handler,
    pub(crate) effect: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Handler {
    Status,
    Help,
    Lexicon,
    Lookup,
    Graph,
    Arcana,
    Consumer,
    Watch,
    Pitlord,
    Save,
}

static OPERATIONS: LazyLock<Vec<Operation>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("catalog.json")).expect("valid bundled Warlock tool catalog")
});

pub fn catalog() -> &'static [Operation] {
    &OPERATIONS
}

pub(crate) fn operation(name: &str) -> Result<&'static Operation> {
    catalog()
        .iter()
        .find(|op| op.name == name)
        .ok_or_else(|| Error::new("unknown_tool", "Select a tool from warlock_help."))
}

pub(crate) type Fields = Map<String, Value>;

pub(crate) trait Arguments {
    fn word(&self, key: &str) -> Option<&str>;
    fn words(&self, key: &str) -> Vec<String>;
    fn enabled(&self, key: &str) -> bool;
    fn number(&self, key: &str, default: u64) -> u64;
    fn flags(&self, keys: &[(&str, &str)], command: &mut Vec<String>);
}

impl Arguments for Fields {
    fn word(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Value::as_str)
    }

    fn words(&self, key: &str) -> Vec<String> {
        self.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|value| value.as_str().map(str::to_owned))
            .collect()
    }

    fn enabled(&self, key: &str) -> bool {
        self.get(key).and_then(Value::as_bool) == Some(true)
    }

    fn number(&self, key: &str, default: u64) -> u64 {
        self.get(key).and_then(Value::as_u64).unwrap_or(default)
    }

    fn flags(&self, keys: &[(&str, &str)], command: &mut Vec<String>) {
        for (key, flag) in keys {
            match self.get(*key) {
                Some(Value::String(value)) => command.extend([(*flag).into(), value.clone()]),
                Some(Value::Number(value)) => command.extend([(*flag).into(), value.to_string()]),
                Some(Value::Bool(true)) => command.push((*flag).into()),
                Some(Value::Array(values)) => command.extend([
                    (*flag).into(),
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(","),
                ]),
                _ => {}
            }
        }
    }
}

impl Operation {
    pub(crate) fn validate(&self, value: &Value) -> Result<Fields> {
        let fields = value
            .as_object()
            .ok_or_else(|| Error::new("invalid_arguments", "Tool arguments must be an object."))?;
        let properties = self.input_schema["properties"].as_object().unwrap();
        for name in self.input_schema["required"].as_array().unwrap() {
            let name = name.as_str().unwrap();
            if !fields.contains_key(name) {
                return Err(Error::new("invalid_arguments", format!("Supply {name}.")));
            }
        }
        for (name, value) in fields {
            if !properties
                .get(name)
                .is_some_and(|schema| field_valid(value, schema))
            {
                return Err(Error::new(
                    "invalid_arguments",
                    format!("Invalid argument {name}."),
                ));
            }
        }
        Ok(fields.clone())
    }
}

fn field_valid(value: &Value, schema: &Value) -> bool {
    if schema["enum"]
        .as_array()
        .is_some_and(|choices| !choices.contains(value))
    {
        return false;
    }
    match schema["type"].as_str() {
        Some("string") => value.as_str().is_some_and(|text| {
            !text.contains('\0')
                && in_range(
                    text.chars().count() as u64,
                    schema,
                    "minLength",
                    "maxLength",
                )
                && schema["pattern"].as_str().is_none_or(|pattern| {
                    Regex::new(pattern)
                        .expect("valid bundled schema pattern")
                        .is_match(text)
                })
        }),
        Some("integer") => value
            .as_u64()
            .is_some_and(|n| in_range(n, schema, "minimum", "maximum")),
        Some("boolean") => value.is_boolean(),
        Some("array") => value.as_array().is_some_and(|values| {
            in_range(values.len() as u64, schema, "minItems", "maxItems")
                && values
                    .iter()
                    .all(|value| field_valid(value, &schema["items"]))
        }),
        Some("object") => value.is_object(),
        other => panic!("Unsupported bundled schema type {other:?}"),
    }
}

fn in_range(n: u64, schema: &Value, minimum: &str, maximum: &str) -> bool {
    schema[minimum].as_u64().is_none_or(|min| n >= min)
        && schema[maximum].as_u64().is_none_or(|max| n <= max)
}
