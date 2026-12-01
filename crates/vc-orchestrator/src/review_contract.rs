use crate::contracts::{extract, relative};
use vc_protocol::{MissionReview, RpcError};

pub const REVIEW: &str = r#"Reviewer contract: Do not edit files. Review the proposed changes and answer with one fenced ```json block. The object has verdict "approve" or "request_changes" and a findings array. Each finding has severity "blocker", "major", or "minor", a repository-relative file, a 1-based line, and a message.
Example:
```json
{"verdict":"approve","findings":[]}
```"#;

pub fn review(text: &str) -> Result<MissionReview, RpcError> {
    let result: MissionReview = extract(text)?;
    if result
        .findings
        .iter()
        .any(|f| f.line == 0 || !relative(&f.file) || f.message.trim().is_empty())
    {
        return Err(RpcError::invalid_params(
            "Review findings require repository-relative files, positive lines, and messages",
        ));
    }
    Ok(result)
}

#[derive(Debug)]
pub struct ReviewFailure {
    pub reason: String,
    pub raw_answer: String,
    /// The turn itself failed (cancelled, timed out, unreachable), not its answer.
    pub turn_error: Option<RpcError>,
}
pub async fn run<F>(
    prompt: String,
    mut turn: impl FnMut(String) -> F,
) -> Result<MissionReview, ReviewFailure>
where
    F: Future<Output = Result<String, RpcError>>,
{
    let raw = turn(prompt).await.map_err(|error| ReviewFailure {
        reason: error.message.clone(),
        raw_answer: String::new(),
        turn_error: Some(error),
    })?;
    match review(&raw) {
        Ok(review) => Ok(review),
        Err(error) => {
            let retry = turn(format!(
                "The previous answer failed validation: {}\nReturn the corrected review.\n{REVIEW}",
                error.message
            ))
            .await
            .map_err(|error| ReviewFailure {
                reason: error.message.clone(),
                raw_answer: raw,
                turn_error: Some(error),
            })?;
            review(&retry).map_err(|error| ReviewFailure {
                reason: error.message,
                raw_answer: retry,
                turn_error: None,
            })
        }
    }
}
