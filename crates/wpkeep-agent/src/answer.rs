//! Reads what came back, which may be from the agent or from anything in
//! front of it.

use reqwest::{Response, StatusCode, header::HeaderMap};
use serde::Deserialize;
use serde_json::Value;
use time::{OffsetDateTime, format_description::well_known::Rfc2822};
use wpkeep_core::contracts::{DiagnosticKey, ErrorCode, Result, UserAction, WpKeepError};

use crate::{client::AgentAddress, errors, problem::Problem, signing::is_answer};

/// The same as over SSH.
const MOST_RECEIVED: usize = 4_000_000;
/// The agent allows two minutes.
const CLOCK_DIFFERENCE: i64 = 120;

pub(crate) struct Received {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl Received {
    pub async fn from(mut answer: Response) -> Result<Self> {
        let (status, headers) = (answer.status(), answer.headers().clone());
        let mut body = Vec::new();
        while let Some(part) = answer
            .chunk()
            .await
            .map_err(|error| errors::no_answer(&error))?
        {
            if body.len() + part.len() > MOST_RECEIVED {
                return Err(WpKeepError::harmless(
                    ErrorCode::InvalidResponse,
                    "The site sent far more than WPKeep asked for.",
                ));
            }
            body.extend_from_slice(&part);
        }
        Ok(Self {
            status,
            headers,
            body,
        })
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }
}

#[derive(Deserialize)]
struct Answer {
    ok: bool,
    output: Option<Value>,
    error: Option<ErrorCode>,
    detail: Option<Value>,
}

/// Nothing in an answer counts until its signature is checked.
pub(crate) fn read(received: Received, from: &AgentAddress, nonce: &str) -> Result<Value> {
    let signed = received
        .header("x-wpkeep-signature")
        .is_some_and(|signature| {
            is_answer(
                from.key(),
                from.place().agent(),
                nonce,
                &received.body,
                signature,
            )
        });
    // A crash in WordPress turns the status into 500, and the answer still
    // counts. So only the signature decides.
    if !signed {
        return Err(not_the_agent(&received, OffsetDateTime::now_utc()));
    }
    match serde_json::from_slice(&received.body) {
        Ok(Answer {
            ok: true,
            output: Some(output),
            ..
        }) => Ok(output),
        Ok(Answer {
            ok: false,
            error: Some(code),
            detail,
            ..
        }) => Err(refusal(code, detail)),
        _ => Err(unreadable()),
    }
}

/// The agent understood the request and said no.
fn refusal(code: ErrorCode, detail: Option<Value>) -> WpKeepError {
    let message = match code {
        ErrorCode::RateLimited => {
            "The agent had too many requests in the last minute. Try again in a minute."
        }
        ErrorCode::NotGranted => "This site's agent isn't allowed to do that.",
        ErrorCode::InvalidInput => "The agent didn't accept this request.",
        ErrorCode::AgentIncompatible => {
            return WpKeepError::harmless(
                code,
                "This site's agent and WPKeep are from different versions. Update both.",
            )
            .with_action(UserAction::UpdateAgent);
        }
        ErrorCode::WordpressError => {
            match detail.and_then(|text| Problem::deserialize(text).ok()) {
                Some(problem) => return WpKeepError::harmless(code, problem.explain()),
                None => return unreadable(),
            }
        }
        ErrorCode::IdentityMismatch => {
            return WpKeepError::harmless(
                code,
                "The site's address or database has changed since its agent was paired. Confirm that it is still the right site.",
            )
            .with_action(UserAction::ConfirmIdentity);
        }
        ErrorCode::FilesystemError => CANNOT_SAVE,
        ErrorCode::UpdateFailed => {
            let reason = detail.as_ref().and_then(|detail| detail["reason"].as_str());
            not_updated(reason.unwrap_or_default())
        }
        _ => return unreadable(),
    };
    WpKeepError::harmless(code, message)
}

fn not_updated(reason: &str) -> &'static str {
    match reason {
        "signature" => "The agent doesn't accept the signature of this update.",
        "older" => "The agent already has this version, or a newer one.",
        "expired" => "The agent's new version is too old to be installed. Update WPKeep first.",
        "php" => "The agent's new version needs a newer PHP than this site has.",
        "entry" => {
            "This update can't replace the agent's main file. Remove the agent from the site and add it again."
        }
        "changed" => "The agent's new version didn't arrive in one piece. Try again.",
        _ => "The agent didn't accept this update.",
    }
}

const CANNOT_SAVE: &str =
    "The agent can't save files in its folder. The website's PHP needs the right to write there.";

pub(crate) fn not_the_agent(received: &Received, now: OffsetDateTime) -> WpKeepError {
    let status = received.status.as_u16();
    let (code, message) = match status {
        _ if received.headers.contains_key("cf-mitigated") => (
            ErrorCode::InvalidResponse,
            "Cloudflare stopped the request. Allow the agent's folder in its firewall.",
        ),
        // Without a signature, so it is only a hint.
        401 if received.header("x-wpkeep-problem") == Some("cannot-save") => {
            (ErrorCode::FilesystemError, CANNOT_SAVE)
        }
        401 if clock_differs(received, now) => (
            ErrorCode::ClockSkew,
            "This computer's clock and the server's differ by more than two minutes. Correct the wrong one.",
        ),
        401 => (
            ErrorCode::RequestRejected,
            "The agent refused WPKeep's signature. It may have to be paired again.",
        ),
        404 | 410 => (
            ErrorCode::InvalidResponse,
            "No agent was found at its address.",
        ),
        300..=399 => (
            ErrorCode::InvalidResponse,
            "The site sends WPKeep to another address. The site may have moved.",
        ),
        403 | 406 | 429 => (
            ErrorCode::InvalidResponse,
            "The host or a firewall blocked the request before it reached the agent.",
        ),
        500..=599 => (
            ErrorCode::InvalidResponse,
            "The server had an error before the agent could answer.",
        ),
        _ => (
            ErrorCode::InvalidResponse,
            "Something other than the agent answered.",
        ),
    };
    WpKeepError::harmless(code, message)
        .with_diagnostic(DiagnosticKey::HttpStatus, status.to_string())
}

/// The agent doesn't say why it refuses, so WPKeep asks the server's clock.
fn clock_differs(received: &Received, now: OffsetDateTime) -> bool {
    received
        .header("date")
        .and_then(|date| OffsetDateTime::parse(date, &Rfc2822).ok())
        .is_some_and(|date| (now - date).whole_seconds().abs() > CLOCK_DIFFERENCE)
}

fn unreadable() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::InvalidResponse,
        "The agent gave an answer that WPKeep doesn't understand.",
    )
}

#[cfg(test)]
mod tests {
    use ed25519_dalek::Signer;
    use serde_json::json;

    use super::*;
    use crate::{
        AgentPlace,
        signing::encode,
        support::{own_key, vectors},
    };

    fn received(status: u16, headers: &[(&'static str, &str)], body: &str) -> Received {
        Received {
            status: StatusCode::from_u16(status).unwrap(),
            headers: headers
                .iter()
                .map(|(name, value)| (name.parse().unwrap(), value.parse().unwrap()))
                .collect(),
            body: body.as_bytes().to_vec(),
        }
    }

    fn signed(status: u16, body: &str) -> Result<Value> {
        let vectors = vectors();
        let one = received(200, &[], body);
        let text = format!(
            "WPKEEP-ANSWER-V1\n{}\nnonce\n{}",
            vectors.agent,
            sha256(&one.body)
        );
        let signature = encode(&own_key().sign(text.as_bytes()).to_bytes());
        let from = AgentAddress::new(
            AgentPlace::new("https://example.com/agent.php", vectors.agent)?,
            own_key().verifying_key().as_bytes(),
        )?;
        read(
            received(status, &[("x-wpkeep-signature", &signature)], body),
            &from,
            "nonce",
        )
    }

    fn sha256(body: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(body)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    #[test]
    fn a_signed_answer_counts_even_after_a_crash() {
        let body = r#"{"ok":true,"output":{"a":1}}"#;
        assert_eq!(signed(200, body).unwrap(), json!({"a": 1}));
        assert_eq!(signed(500, body).unwrap(), json!({"a": 1}));
    }

    #[test]
    fn what_the_agent_says_becomes_an_error() {
        for (word, code) in [
            ("RATE_LIMITED", ErrorCode::RateLimited),
            ("NOT_GRANTED", ErrorCode::NotGranted),
            ("AGENT_INCOMPATIBLE", ErrorCode::AgentIncompatible),
            ("INVALID_INPUT", ErrorCode::InvalidInput),
            // An agent can't tell WPKeep that its vault is locked.
            ("VAULT_LOCKED", ErrorCode::InvalidResponse),
            ("SOMETHING_NEW", ErrorCode::InvalidResponse),
        ] {
            let body = json!({"ok": false, "error": word}).to_string();
            assert_eq!(signed(200, &body).unwrap_err().code, code, "{word}");
        }
        for body in ["", "{}", "[]", r#"{"ok":true}"#, r#"{"ok":false}"#] {
            let code = signed(200, body).unwrap_err().code;
            assert_eq!(code, ErrorCode::InvalidResponse, "{body}");
        }
    }

    #[test]
    fn an_answer_from_anything_else_says_what_is_in_the_way() {
        let code = |status, headers: &[(&'static str, &str)]| {
            let now = OffsetDateTime::parse("Wed, 30 Dec 2026 08:00:00 GMT", &Rfc2822).unwrap();
            let error = not_the_agent(&received(status, headers, "<html>secret"), now);
            assert!(!error.message.contains("secret"));
            (error.code, error.message)
        };
        let right = ("date", "Wed, 30 Dec 2026 07:58:30 GMT");
        let wrong = ("date", "Wed, 30 Dec 2026 07:57:00 GMT");
        assert_eq!(code(401, &[right]).0, ErrorCode::RequestRejected);
        assert_eq!(code(401, &[]).0, ErrorCode::RequestRejected);
        assert_eq!(code(401, &[wrong]).0, ErrorCode::ClockSkew);
        for (status, word) in [
            (404, "No agent"),
            (301, "another address"),
            (403, "blocked"),
            (502, "an error"),
            (200, "Something other"),
        ] {
            let (code, message) = code(status, &[]);
            assert_eq!(code, ErrorCode::InvalidResponse);
            assert!(message.contains(word), "{status}: {message}");
        }
        let (_, message) = code(403, &[("cf-mitigated", "challenge")]);
        assert!(message.contains("Cloudflare"), "{message}");
    }
}
