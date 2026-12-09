use std::collections::BTreeSet;

fn normalize_unique_sorted<F>(values: &[String], map: F) -> Vec<String>
where
    F: Fn(&str) -> String,
{
    let mut set = BTreeSet::new();
    for value in values {
        let normalized = map(value);
        if !normalized.is_empty() {
            set.insert(normalized);
        }
    }
    set.into_iter().collect()
}

pub fn normalize_path(value: &str) -> String {
    let mut v = value.trim().replace('\\', "/");
    if v == "." || v == "./" || v == "/" {
        return ".".to_owned();
    }
    if let Some(stripped) = v.strip_prefix("./") {
        v = stripped.to_owned();
    }
    if let Some(stripped) = v.strip_suffix("/**") {
        v = stripped.to_owned();
    }
    v.trim_matches('/').to_owned()
}

pub fn normalize_glob(value: &str) -> String {
    let v = value.trim().replace('\\', "/");
    if v == "." || v == "./" || v == "/" {
        return ".".to_owned();
    }
    v.strip_prefix("./").unwrap_or(&v).to_owned()
}

pub fn normalize_prefixes(values: &[String]) -> Vec<String> {
    normalize_unique_sorted(values, normalize_path)
}

pub fn normalize_globs(values: &[String]) -> Vec<String> {
    normalize_unique_sorted(values, normalize_glob)
}

pub fn normalize_names(values: &[String]) -> Vec<String> {
    normalize_unique_sorted(values, |v| v.trim().to_owned())
}

pub fn normalize_lower_names(values: &[String]) -> Vec<String> {
    normalize_unique_sorted(values, |v| v.trim().to_ascii_lowercase())
}

pub fn normalize_kinds(values: &[String]) -> Vec<String> {
    normalize_lower_names(values)
}

pub fn normalize_relations(values: &[String]) -> Vec<String> {
    normalize_lower_names(values)
}

pub fn normalize_includes(values: &[String]) -> Vec<String> {
    normalize_names(values)
}
