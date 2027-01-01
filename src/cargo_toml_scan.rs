//! TOML config text scanner for `[build]`/`[target.*]` `rustflags` and `rustc-wrapper` (`H1`, `M10`, `N1`).

/// Parses TOML text to detect `rustflags` under `[build]`/`[target.*]` (including top-level dotted
/// keys and inline tables) and `rustc-wrapper` / `rustc-workspace-wrapper` under `[build]`.
pub fn inspect_config_text(text: &str) -> (bool, Option<String>) {
    let mut section = String::new();
    let mut has_rustflags = false;
    let mut wrapper: Option<String> = None;

    for raw_line in text.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let inner = line.trim_start_matches('[').trim_end_matches(']').trim();
            section = inner.to_string();
            continue;
        }

        let Some((raw_key, raw_val)) = line.split_once('=') else {
            continue;
        };
        let parts = split_toml_key_path(raw_key.trim());
        let val = raw_val.trim();
        if parts.is_empty() {
            continue;
        }

        let in_build = section == "build";
        let in_target = section == "target" || section.starts_with("target.");

        if in_build || in_target {
            let last = parts.last().map(String::as_str).unwrap_or("");
            if last == "rustflags" {
                has_rustflags = true;
            }
            if val.starts_with('{') {
                let (rf, w) = inspect_inline_table(val);
                has_rustflags |= rf;
                if in_build && wrapper.is_none() {
                    wrapper = w;
                }
            }
            if in_build && (last == "rustc-wrapper" || last == "rustc-workspace-wrapper") {
                if let Some(w) = extract_quoted_value(val) {
                    if wrapper.is_none() {
                        wrapper = Some(w);
                    }
                }
            }
        } else if section.is_empty() {
            let first = parts[0].as_str();
            let last = parts.last().map(String::as_str).unwrap_or("");
            if first == "build" {
                if parts.len() == 2 && last == "rustflags" {
                    has_rustflags = true;
                } else if parts.len() == 2
                    && (last == "rustc-wrapper" || last == "rustc-workspace-wrapper")
                {
                    if let Some(w) = extract_quoted_value(val) {
                        if wrapper.is_none() {
                            wrapper = Some(w);
                        }
                    }
                } else if parts.len() == 1 && val.starts_with('{') {
                    let (rf, w) = inspect_inline_table(val);
                    has_rustflags |= rf;
                    if wrapper.is_none() {
                        wrapper = w;
                    }
                }
            } else if first == "target" {
                if parts.len() >= 3 && last == "rustflags" {
                    has_rustflags = true;
                } else if val.starts_with('{') {
                    let (rf, _) = inspect_inline_table(val);
                    has_rustflags |= rf;
                }
            }
        }
    }
    (has_rustflags, wrapper)
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_single && !in_double => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn split_toml_key_path(raw_key: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for ch in raw_key.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '.' if !in_single && !in_double => {
                let seg = cur.trim();
                if !seg.is_empty() {
                    out.push(seg.to_string());
                }
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    let seg = cur.trim();
    if !seg.is_empty() {
        out.push(seg.to_string());
    }
    out
}

fn extract_quoted_value(val: &str) -> Option<String> {
    let trimmed = val.trim();
    let unquoted = trimmed.trim_matches('"').trim_matches('\'').trim();
    if unquoted.is_empty() {
        None
    } else {
        Some(unquoted.to_string())
    }
}

fn inspect_inline_table(val: &str) -> (bool, Option<String>) {
    let mut has_rf = false;
    let mut wrapper: Option<String> = None;
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut bracket_depth = 0usize;
    let mut token_start = 0usize;
    let bytes = val.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let ch = bytes[i] as char;
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if in_double && ch == '\\' {
            escaped = true;
            i += 1;
            continue;
        }
        if ch == '"' && !in_single {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if ch == '\'' && !in_double {
            in_single = !in_single;
            i += 1;
            continue;
        }
        if !in_single && !in_double {
            match ch {
                '[' => bracket_depth += 1,
                ']' => bracket_depth = bracket_depth.saturating_sub(1),
                '{' | ',' | '}' if bracket_depth == 0 => {
                    token_start = i + 1;
                }
                '=' if bracket_depth == 0 => {
                    let key_slice = &val[token_start..i];
                    let parts = split_toml_key_path(key_slice.trim());
                    let last = parts.last().map(String::as_str).unwrap_or("");
                    if last == "rustflags" {
                        has_rf = true;
                    } else if (last == "rustc-wrapper" || last == "rustc-workspace-wrapper")
                        && wrapper.is_none()
                    {
                        let rest = &val[i + 1..];
                        let end = rest.find([',', '}']).unwrap_or(rest.len());
                        wrapper = extract_quoted_value(&rest[..end]);
                    }
                    token_start = i + 1;
                }
                _ => {}
            }
        }
        i += 1;
    }
    (has_rf, wrapper)
}
