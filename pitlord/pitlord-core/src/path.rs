use crate::error::PitlordError;
use crate::graph::Node;

/// Go `internal/arcana/graph_load.go:normalizeGraphPath`.
pub fn normalize_graph_path(raw: &str) -> String {
    let mut p = raw.trim().replace('\\', "/");
    if p == "." || p == "./" || p == "/" {
        return ".".to_owned();
    }
    if let Some(stripped) = p.strip_prefix("./") {
        p = stripped.to_owned();
    }
    p.trim_matches('/').to_owned()
}

/// Go `internal/arcana/graph_load.go:matchesPathPrefixes`.
pub fn matches_path_prefixes(path: &str, prefixes: &[String]) -> bool {
    let path = normalize_graph_path(path);
    for prefix in prefixes {
        let prefix = normalize_graph_path(prefix);
        if prefix == "." || path == prefix || path.starts_with(&format!("{prefix}/")) {
            return true;
        }
    }
    false
}

/// POSIX `path.Dir` semantics (never OS-dependent, safe on Windows).
pub fn posix_dir(path: &str) -> &str {
    if path.is_empty() {
        return ".";
    }
    match path.rfind('/') {
        None => ".",
        Some(0) => "/",
        Some(idx) => {
            let mut end = idx;
            while end > 0 && path.as_bytes()[end - 1] == b'/' {
                end -= 1;
            }
            if end == 0 { "/" } else { &path[..end] }
        }
    }
}

/// POSIX `path.Base` semantics.
pub fn posix_base(path: &str) -> &str {
    if path.is_empty() {
        return ".";
    }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/";
    }
    match trimmed.rfind('/') {
        Some(idx) => &trimmed[idx + 1..],
        None => trimmed,
    }
}

/// POSIX `path.Ext` semantics.
pub fn posix_ext(path: &str) -> &str {
    let base = posix_base(path);
    match base.rfind('.') {
        Some(idx) => &base[idx..],
        None => "",
    }
}

/// POSIX `path.Clean` semantics (strictly `/`-delimited).
pub fn posix_clean(path: &str) -> String {
    if path.is_empty() {
        return ".".to_owned();
    }
    let rooted = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if let Some(&last) = parts.last() {
                    if last != ".." {
                        parts.pop();
                    } else if !rooted {
                        parts.push("..");
                    }
                } else if !rooted {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    if rooted {
        if parts.is_empty() {
            "/".to_owned()
        } else {
            format!("/{}", parts.join("/"))
        }
    } else if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}

/// Go `internal/arcana/qualified.go:splitQualifiedName`.
pub fn split_qualified_name(value: &str) -> Result<(String, String), PitlordError> {
    let trimmed = value.trim();
    let Some(sep) = trimmed.rfind("::") else {
        return Err(PitlordError::invalid(format!(
            "qualified symbol \"{value}\" must use path::name"
        )));
    };
    if sep == 0 || sep + 2 >= trimmed.len() {
        return Err(PitlordError::invalid(format!(
            "qualified symbol \"{value}\" must use path::name"
        )));
    }
    let path = trimmed[..sep].trim();
    let name = trimmed[sep + 2..].trim();
    if path.is_empty() || name.is_empty() {
        return Err(PitlordError::invalid(format!(
            "qualified symbol \"{value}\" must use path::name"
        )));
    }
    Ok((path.to_owned(), name.to_owned()))
}

pub fn qualified_node_name(node: &Node) -> String {
    format!("{}::{}", node.path, node.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_helpers_match_go_path_semantics() {
        assert_eq!(posix_dir("a/b/c.go"), "a/b");
        assert_eq!(posix_dir("c.go"), ".");
        assert_eq!(posix_dir(""), ".");
        assert_eq!(posix_dir("/a"), "/");
        assert_eq!(posix_base("a/b/c.go"), "c.go");
        assert_eq!(posix_base("a/b/"), "b");
        assert_eq!(posix_ext("a/b/c.go"), ".go");
        assert_eq!(posix_ext("a.b/c"), "");
        assert_eq!(posix_clean("./a/b/../c"), "a/c");
        assert_eq!(posix_clean("../a"), "../a");
        assert_eq!(posix_clean(""), ".");
    }

    #[test]
    fn split_qualified_name_uses_last_separator() {
        let (p, n) = split_qualified_name("src/mod.rs::Foo::bar").unwrap();
        assert_eq!(p, "src/mod.rs::Foo");
        assert_eq!(n, "bar");
        assert!(split_qualified_name("no_sep").is_err());
        assert!(split_qualified_name("::bar").is_err());
        assert!(split_qualified_name("foo::").is_err());
    }
}
