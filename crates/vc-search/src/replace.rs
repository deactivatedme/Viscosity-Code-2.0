use crate::{pattern, scoped};
use regex::{Captures, Regex};
use std::path::Path;
use vc_fs::PathPolicy;
use vc_protocol::{
    RpcError, SearchReplaceError, SearchReplaceFile, SearchReplaceParams, SearchReplaceResult,
    WriteFileParams,
};

pub fn replace(root: &Path, params: SearchReplaceParams) -> Result<SearchReplaceResult, RpcError> {
    let pattern = pattern::compile(
        &params.query,
        params.is_regex,
        params.case_sensitive,
        params.whole_word,
    )?;
    let policy = scoped(root)?;
    let mut total_replacements = 0u32;
    let results = params
        .paths
        .into_iter()
        .map(|path| {
            let absolute = root.join(&path);
            match replace_file(
                &policy,
                &absolute,
                &pattern,
                &params.replacement,
                params.is_regex,
            ) {
                Ok(replacements) => {
                    total_replacements = total_replacements.saturating_add(replacements);
                    SearchReplaceFile {
                        path,
                        replacements,
                        error: None,
                    }
                }
                Err(error) => SearchReplaceFile {
                    path,
                    replacements: 0,
                    error: Some(SearchReplaceError {
                        code: error.code,
                        message: error.message,
                    }),
                },
            }
        })
        .collect();
    Ok(SearchReplaceResult {
        results,
        total_replacements,
    })
}

fn replace_file(
    policy: &PathPolicy,
    path: &Path,
    regex: &Regex,
    replacement: &str,
    is_regex: bool,
) -> Result<u32, RpcError> {
    let file = policy.read_file(path, Some(64 * 1024 * 1024), None)?;
    let mut content = String::with_capacity(file.content.len());
    let mut count = 0u32;
    for (line, ending) in pattern::line_segments(&file.content) {
        let replaced = regex.replace_all(line, |captures: &Captures<'_>| {
            count = count.saturating_add(1);
            if is_regex {
                let mut out = String::new();
                captures.expand(replacement, &mut out);
                out
            } else {
                replacement.to_owned()
            }
        });
        let line_ending = if ending == "\r\n"
            || (ending.is_empty() && file.line_ending == vc_protocol::LineEnding::Crlf)
        {
            "\r\n"
        } else {
            "\n"
        };
        if line_ending == "\r\n" && replaced.contains('\n') {
            content.push_str(&replaced.replace("\r\n", "\n").replace('\n', "\r\n"));
        } else {
            content.push_str(&replaced);
        }
        content.push_str(ending);
    }
    if content == file.content {
        return Ok(0);
    }
    let path = path
        .to_str()
        .ok_or_else(|| RpcError::unsupported("Path is not valid UTF-8"))?;
    policy.write_file(WriteFileParams {
        path: path.into(),
        content,
        encoding: Some(file.encoding),
        has_bom: Some(file.has_bom),
        expected_hash: Some(file.hash),
        force: None,
    })?;
    Ok(count)
}
