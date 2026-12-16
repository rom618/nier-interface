use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub struct SrcFile {
    pub rel: String,
    pub text: String,
}

pub fn src_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            walk(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

pub fn rust_files() -> Vec<SrcFile> {
    let src = src_dir();
    let mut paths = Vec::new();
    walk(&src, &mut paths);
    paths.sort();
    paths
        .into_iter()
        .map(|p| SrcFile {
            rel: p.strip_prefix(&src).unwrap().to_string_lossy().replace('\\', "/"),
            text: std::fs::read_to_string(&p).unwrap(),
        })
        .collect()
}

pub fn prod_part(text: &str) -> &str {
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        if line.trim() == "#[cfg(test)]" {
            return &text[..offset];
        }
        offset += line.len();
    }
    text
}

pub fn module_of(rel: &str) -> String {
    let parts: Vec<&str> = rel.split('/').collect();
    let stem = |s: &str| s.strip_suffix(".rs").unwrap_or(s).to_string();
    if parts[0] == "services" && parts.len() > 1 {
        return stem(parts[1]);
    }
    stem(parts[0])
}

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

pub fn mask(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = b.to_vec();
    let n = b.len();
    let blank = |out: &mut Vec<u8>, from: usize, to: usize| {
        for k in from..to.min(out.len()) {
            if out[k] != b'\n' {
                out[k] = b' ';
            }
        }
    };
    let mut i = 0;
    while i < n {
        let c = b[i];
        if c == b'/' && i + 1 < n && b[i + 1] == b'/' {
            let end = b[i..].iter().position(|&x| x == b'\n').map_or(n, |p| i + p);
            blank(&mut out, i, end);
            i = end;
        } else if c == b'/' && i + 1 < n && b[i + 1] == b'*' {
            let mut depth = 1;
            let mut j = i + 2;
            while j < n && depth > 0 {
                if b[j] == b'/' && j + 1 < n && b[j + 1] == b'*' {
                    depth += 1;
                    j += 2;
                } else if b[j] == b'*' && j + 1 < n && b[j + 1] == b'/' {
                    depth -= 1;
                    j += 2;
                } else {
                    j += 1;
                }
            }
            blank(&mut out, i, j);
            i = j;
        } else if (c == b'r' || (c == b'b' && i + 1 < n && b[i + 1] == b'r')) && (i == 0 || !is_ident(b[i - 1])) {
            let mut j = if c == b'b' { i + 2 } else { i + 1 };
            let mut hashes = 0;
            while j < n && b[j] == b'#' {
                hashes += 1;
                j += 1;
            }
            if j < n && b[j] == b'"' {
                let mut k = j + 1;
                loop {
                    if k >= n {
                        break;
                    }
                    if b[k] == b'"' && b[k + 1..].iter().take(hashes).filter(|&&x| x == b'#').count() == hashes {
                        k += 1 + hashes;
                        break;
                    }
                    k += 1;
                }
                blank(&mut out, j + 1, k.saturating_sub(1 + hashes));
                i = k;
            } else {
                i += 1;
            }
        } else if c == b'"' {
            let mut j = i + 1;
            while j < n && b[j] != b'"' {
                if b[j] == b'\\' {
                    j += 1;
                }
                j += 1;
            }
            blank(&mut out, i + 1, j);
            i = j + 1;
        } else if c == b'\'' {
            if i + 1 < n && b[i + 1] == b'\\' {
                let mut j = i + 2;
                while j < n && b[j] != b'\'' {
                    j += 1;
                }
                blank(&mut out, i + 1, j);
                i = j + 1;
            } else if i + 2 < n && b[i + 2] == b'\'' {
                blank(&mut out, i + 1, i + 2);
                i += 3;
            } else {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn fn_lengths(text: &str) -> Vec<(String, usize)> {
    let masked = mask(text);
    let b = masked.as_bytes();
    let n = b.len();
    let mut line_starts = vec![0usize];
    for (i, &c) in b.iter().enumerate() {
        if c == b'\n' {
            line_starts.push(i + 1);
        }
    }
    let line_of = |pos: usize| line_starts.partition_point(|&s| s <= pos);
    let mut out = Vec::new();
    let mut i = 0;
    while i + 3 < n {
        if b[i] == b'f' && b[i + 1] == b'n' && b[i + 2] == b' ' && (i == 0 || !is_ident(b[i - 1])) && (b[i + 3].is_ascii_alphabetic() || b[i + 3] == b'_') {
            let mut j = i + 3;
            while j < n && is_ident(b[j]) {
                j += 1;
            }
            let name = masked[i + 3..j].to_string();
            let mut depth = 0i32;
            let mut open = None;
            while j < n {
                match b[j] {
                    b'(' | b'[' => depth += 1,
                    b')' | b']' => depth -= 1,
                    b';' if depth == 0 => break,
                    b'{' if depth == 0 => {
                        open = Some(j);
                        break;
                    }
                    _ => {}
                }
                j += 1;
            }
            if let Some(start) = open {
                let mut d = 0i32;
                let mut k = start;
                while k < n {
                    if b[k] == b'{' {
                        d += 1;
                    } else if b[k] == b'}' {
                        d -= 1;
                        if d == 0 {
                            break;
                        }
                    }
                    k += 1;
                }
                out.push((name, line_of(k.min(n - 1)) - line_of(i) + 1));
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    out
}

pub fn count_all(hay: &str, needle: &str) -> usize {
    hay.matches(needle).count()
}

pub fn ratchet(label: &str, current: &BTreeMap<String, usize>, table: &[(&str, usize)]) -> Vec<String> {
    let mut problems = Vec::new();
    let keys: Vec<&str> = table.iter().map(|(k, _)| *k).collect();
    let mut sorted = keys.clone();
    sorted.sort();
    sorted.dedup();
    if sorted != keys {
        problems.push(format!("{label}: table is not sorted or has duplicates"));
    }
    let want: BTreeMap<&str, usize> = table.iter().copied().collect();
    for (k, &v) in current {
        match want.get(k.as_str()) {
            None => problems.push(format!("{label}: new offender (\"{k}\", {v}),")),
            Some(&w) if v > w => problems.push(format!("{label}: grew, was {w}: (\"{k}\", {v}),")),
            Some(&w) if v < w => problems.push(format!("{label}: shrank, tighten the table: (\"{k}\", {v}), was {w}")),
            _ => {}
        }
    }
    for (k, w) in &want {
        if !current.contains_key(*k) {
            problems.push(format!("{label}: no longer offends, delete (\"{k}\", {w}),"));
        }
    }
    problems
}

pub fn print_table(label: &str, current: &BTreeMap<String, usize>) {
    println!("{label}: {} entries", current.len());
    for (k, v) in current {
        println!("    (\"{k}\", {v}),");
    }
}
