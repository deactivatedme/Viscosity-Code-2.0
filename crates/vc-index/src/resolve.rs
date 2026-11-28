use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

fn clean(path: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for item in path.components() {
        match item {
            Component::Normal(part) => parts.push(part.to_str()?),
            Component::CurDir => (),
            Component::ParentDir => {
                parts.pop()?;
            }
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

fn parent(path: &Path) -> &Path {
    path.parent().unwrap_or_else(|| Path::new(""))
}

fn candidates(
    base: &Path,
    suffixes: &[&str],
    directory_entries: &[&str],
    files: &BTreeSet<String>,
) -> Option<String> {
    let base = clean(base)?;
    std::iter::once(base.clone())
        .chain(suffixes.iter().map(|suffix| format!("{base}{suffix}")))
        .chain(directory_entries.iter().map(|suffix| {
            if base.is_empty() {
                (*suffix).into()
            } else {
                format!("{base}/{suffix}")
            }
        }))
        .find(|path| files.contains(path))
}

pub(crate) fn resolve(
    path: &str,
    lang: &str,
    module: &str,
    target: &str,
    files: &BTreeSet<String>,
) -> Option<String> {
    let path = Path::new(path);
    let dir = parent(path);
    match lang {
        "typescript" | "tsx" | "javascript"
            if module.starts_with("./") || module.starts_with("../") =>
        {
            let base = dir.join(module);
            candidates(
                &base,
                &[".ts", ".tsx", ".js", ".jsx", ".mts", ".cts", ".mjs", ".cjs"],
                &["index.ts", "index.tsx", "index.js", "index.jsx"],
                files,
            )
            .or_else(|| {
                (matches!(base.extension()?.to_str()?, "js" | "mjs" | "cjs"))
                    .then(|| {
                        ["ts", "tsx", "mts", "cts"].iter().find_map(|ext| {
                            clean(&base.with_extension(ext)).filter(|value| files.contains(value))
                        })
                    })
                    .flatten()
            })
        }
        "python" => {
            let dots = module.bytes().take_while(|byte| *byte == b'.').count();
            let mut base = if dots == 0 {
                PathBuf::new()
            } else {
                dir.to_owned()
            };
            for _ in 1..dots {
                if !base.pop() {
                    return None;
                }
            }
            let module = module[dots..].replace('.', "/");
            let base = base.join(module);
            if !target.is_empty()
                && target != "*"
                && let Some(found) = candidates(
                    &base.join(target.replace('.', "/")),
                    &[".py", ".pyi"],
                    &["__init__.py"],
                    files,
                )
            {
                return Some(found);
            }
            candidates(&base, &[".py", ".pyi"], &["__init__.py"], files)
        }
        "rust" if target == "mod" => {
            let stem = path.file_stem()?.to_str()?;
            let base = if matches!(stem, "lib" | "main" | "mod") {
                dir.to_owned()
            } else {
                dir.join(stem)
            };
            candidates(&base.join(module), &[".rs"], &["mod.rs"], files)
        }
        "rust" if target == "use" => {
            let stem = path.file_stem()?.to_str()?;
            let current = if matches!(stem, "lib" | "main" | "mod") {
                dir.to_owned()
            } else {
                dir.join(stem)
            };
            let (prefix, rest) = module.split_once("::")?;
            let mut base = match prefix {
                "crate" => dir
                    .ancestors()
                    .find(|ancestor| {
                        ["lib.rs", "main.rs"].iter().any(|name| {
                            clean(&ancestor.join(name)).is_some_and(|key| files.contains(&key))
                        })
                    })?
                    .to_owned(),
                "super" => parent(&current).to_owned(),
                "self" => current,
                _ => return None,
            };
            let mut best = None;
            for part in rest.split("::") {
                let part = part.split([' ', '{', '*']).next().unwrap_or("");
                if part == "super" {
                    base.pop();
                    continue;
                }
                if part.is_empty() {
                    break;
                }
                base.push(part);
                if let Some(found) = candidates(&base, &[".rs"], &["mod.rs"], files) {
                    best = Some(found);
                }
            }
            best
        }
        "go" => {
            let mut directories = BTreeSet::new();
            for file in files
                .iter()
                .filter(|item| item.ends_with(".go") && !item.ends_with("_test.go"))
            {
                let directory = file.rsplit_once('/').map_or("", |(prefix, _)| prefix);
                if !directory.is_empty()
                    && (module == directory || module.ends_with(&format!("/{directory}")))
                {
                    directories.insert(directory);
                }
            }
            let longest = directories.into_iter().max_by_key(|item| item.len())?;
            let prefix = format!("{longest}/");
            files
                .range(prefix.clone()..)
                .take_while(|item| item.starts_with(&prefix))
                .find(|item| {
                    item.ends_with(".go")
                        && !item.ends_with("_test.go")
                        && !item[prefix.len()..].contains('/')
                })
                .cloned()
        }
        _ => None,
    }
}
