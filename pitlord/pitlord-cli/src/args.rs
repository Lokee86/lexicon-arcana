use std::collections::BTreeMap;
use std::time::Duration;

use pitlord_core::PitlordError;

/// Minimal Go `flag`-compatible argument parser supporting `-flag`, `--flag`,
/// `-flag=val`, `--flag=val`, boolean flags, and repeatable flags.
#[derive(Debug, Default)]
pub struct ParsedArgs {
    pub flags: BTreeMap<String, Vec<String>>,
    pub bools: BTreeMap<String, bool>,
    pub positionals: Vec<String>,
}

impl ParsedArgs {
    pub fn parse(args: &[String], bool_flags: &[&str]) -> Result<Self, PitlordError> {
        let mut out = Self::default();
        let mut i = 0;
        while i < args.len() {
            let arg = &args[i];
            if arg == "--" {
                out.positionals.extend_from_slice(&args[i + 1..]);
                break;
            }
            if !arg.starts_with('-') || arg == "-" {
                out.positionals.push(arg.clone());
                i += 1;
                continue;
            }
            let trimmed = arg.trim_start_matches('-');
            if let Some((name, val)) = trimmed.split_once('=') {
                if bool_flags.contains(&name) {
                    let b = match val {
                        "1" | "t" | "T" | "true" | "TRUE" | "True" => true,
                        "0" | "f" | "F" | "false" | "FALSE" | "False" => false,
                        _ => {
                            return Err(PitlordError::invalid(format!(
                                "invalid boolean value \"{val}\" for -{name}"
                            )));
                        }
                    };
                    out.bools.insert(name.to_owned(), b);
                } else {
                    out.flags
                        .entry(name.to_owned())
                        .or_default()
                        .push(val.to_owned());
                }
                i += 1;
            } else if bool_flags.contains(&trimmed) {
                out.bools.insert(trimmed.to_owned(), true);
                i += 1;
            } else {
                let Some(val) = args.get(i + 1) else {
                    return Err(PitlordError::invalid(format!(
                        "flag needs an argument: -{trimmed}"
                    )));
                };
                out.flags
                    .entry(trimmed.to_owned())
                    .or_default()
                    .push(val.clone());
                i += 2;
            }
        }
        Ok(out)
    }

    pub fn last(&self, name: &str) -> Option<&str> {
        self.flags.get(name)?.last().map(String::as_str)
    }

    pub fn opt_non_empty(&self, name: &str) -> Option<&str> {
        self.last(name).map(str::trim).filter(|s| !s.is_empty())
    }

    pub fn get_or(&self, name: &str, default: &str) -> String {
        self.last(name).unwrap_or(default).to_owned()
    }

    pub fn flag_bool(&self, name: &str) -> bool {
        self.bools.get(name).copied().unwrap_or(false)
    }

    pub fn positive_usize(&self, name: &str, default: usize) -> Result<usize, PitlordError> {
        let Some(raw) = self.opt_non_empty(name) else {
            return Ok(default);
        };
        let val: usize = raw
            .parse()
            .map_err(|_| PitlordError::invalid(format!("--{name} must be a positive integer")))?;
        if val == 0 {
            return Err(PitlordError::invalid(format!(
                "--{name} must be a positive integer"
            )));
        }
        Ok(val)
    }
}

pub fn validate_format(format: &str, allowed: &[&str]) -> Result<(), PitlordError> {
    if allowed.contains(&format) {
        Ok(())
    } else {
        Err(PitlordError::invalid(format!(
            "unsupported format \"{format}\""
        )))
    }
}

pub fn split_comma_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Parses Go `time.ParseDuration` strings (`ms`, `s`, `m`, `h`, e.g. `2m`, `1m30s`, `500ms`).
pub fn parse_go_duration(raw: &str) -> Result<Duration, PitlordError> {
    let s = raw.trim();
    if s.is_empty() || s.starts_with('-') {
        return Err(PitlordError::invalid("--timeout must be positive"));
    }
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut total_ns: u128 = 0;
    while i < bytes.len() {
        let num_start = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
            i += 1;
        }
        if i == num_start {
            return Err(PitlordError::invalid(format!("invalid duration \"{raw}\"")));
        }
        let value: f64 = s[num_start..i]
            .parse()
            .map_err(|_| PitlordError::invalid(format!("invalid duration \"{raw}\"")))?;
        let unit_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_digit() && bytes[i] != b'.' {
            i += 1;
        }
        let unit = &s[unit_start..i];
        let mult_ns: f64 = match unit {
            "ns" => 1.0,
            "us" | "µs" | "μs" => 1_000.0,
            "ms" => 1_000_000.0,
            "s" => 1_000_000_000.0,
            "m" => 60.0 * 1_000_000_000.0,
            "h" => 3600.0 * 1_000_000_000.0,
            _ => return Err(PitlordError::invalid(format!("invalid duration \"{raw}\""))),
        };
        total_ns = total_ns.saturating_add((value * mult_ns) as u128);
    }
    if total_ns == 0 {
        return Err(PitlordError::invalid("--timeout must be positive"));
    }
    Ok(Duration::from_nanos(total_ns.min(u64::MAX as u128) as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_go_flags_and_durations() {
        let raw: Vec<String> = ["-policy", "p.json", "--timeout=2m30s", "--strict"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let parsed = ParsedArgs::parse(&raw, &["strict"]).unwrap();
        assert_eq!(parsed.last("policy"), Some("p.json"));
        assert_eq!(
            parse_go_duration(parsed.last("timeout").unwrap()).unwrap(),
            Duration::from_secs(150)
        );
        assert!(parsed.flag_bool("strict"));
    }
}
