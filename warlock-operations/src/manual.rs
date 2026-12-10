use serde_json::{Value, json};

use crate::{
    Error, Result, catalog,
    catalog::{Arguments, operation},
};

pub struct Skill {
    pub name: &'static str,
    pub description: &'static str,
    pub document: &'static str,
}

static SKILLS: [Skill; 5] = [
    Skill {
        name: "warlock",
        description: "Set up a checkout and run a repository investigation or refactor review.",
        document: include_str!("../skills/warlock/SKILL.md"),
    },
    Skill {
        name: "lexicon",
        description: "Find declarations, references, direct calls, and language adapter coverage.",
        document: include_str!("../skills/lexicon/SKILL.md"),
    },
    Skill {
        name: "arcana",
        description: "Trace graph paths, reachability, impact, and snapshot differences.",
        document: include_str!("../skills/arcana/SKILL.md"),
    },
    Skill {
        name: "pitlord-diagnostics",
        description: "Inspect architecture, run analyzers, and explain diagnostic evidence.",
        document: include_str!("../skills/pitlord-diagnostics/SKILL.md"),
    },
    Skill {
        name: "pitlord-policy",
        description: "Draft, validate, evaluate, and review architecture policy and baselines.",
        document: include_str!("../skills/pitlord-policy/SKILL.md"),
    },
];

pub fn skills() -> &'static [Skill] {
    &SKILLS
}

pub fn help(arguments: &Value) -> Result<Value> {
    let args = operation("warlock_help")?.validate(arguments)?;
    let topic = args.word("topic").unwrap_or("manual");
    if topic == "manual" {
        return Ok(json!({"text": include_str!("../MANUAL.md")}));
    }
    if topic == "tools" {
        return Ok(json!({"tools": catalog().iter().map(|op| json!({
            "name": op.name, "description": op.description
        })).collect::<Vec<_>>()}));
    }
    if let Some(skill) = skills().iter().find(|skill| skill.name == topic) {
        return Ok(json!({"text": skill.document}));
    }
    let op = operation(topic).map_err(|_| {
        Error::new(
            "unknown_topic",
            "Use manual, tools, a bundled skill name, or an exact tool name.",
        )
    })?;
    Ok(
        json!({"name": op.name, "description": op.description, "input_schema": op.input_schema, "effect": op.effect}),
    )
}
