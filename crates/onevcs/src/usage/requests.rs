//! Every request a report sends, counted where it is sent and stopped at the ceiling.

use serde::Serialize;

use crate::gh::{self, Fault, Response, Unanswered, HOST};

/// The most requests one report sends, account lookups included.
pub(super) const REQUEST_CEILING: u32 = 60;

/// What a report sent GitHub.
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub(super) struct Sent {
    /// Every request: the three below together.
    pub sent: u32,
    pub account_lookups: u32,
    pub listings: u32,
    pub downloads: u32,
}

/// What a request is for.
#[derive(Debug, Clone, Copy)]
pub(super) enum Purpose {
    Account,
    Listing,
}

/// What became of one request.
pub(super) enum Reply {
    /// GitHub answered, whatever the status.
    Answered(Response),
    /// It did not, as far as can be told: a rate limit, a failure on its side, no response,
    /// or a `gh` that started and could not be read.
    Unanswered(String),
    /// Nothing was sent, because `gh` would not start.
    NotStarted(String),
}

/// Sends a report's requests through this crate's one `gh` spawn site.
#[derive(Debug, Default)]
pub(super) struct Requests {
    sent: Sent,
    /// Why no further CI request is sent: GitHub refused one for its rate limit.
    limited: Option<String>,
}

impl Requests {
    pub fn sent(&self) -> Sent {
        self.sent
    }

    /// Whether another request may be sent; otherwise, why not.
    pub fn admits(&self) -> Result<(), String> {
        if self.sent.sent >= REQUEST_CEILING {
            return Err(format!(
                "this report had sent the {REQUEST_CEILING} requests one report stops at; run it \
                 again to read on"
            ));
        }
        match &self.limited {
            Some(limited) => Err(format!("not asked, because {limited}")),
            None => Ok(()),
        }
    }

    /// One `GET` of an API path, as `token` where one is given and as `gh` is signed in
    /// otherwise. The caller has asked [`Requests::admits`].
    pub fn get(&mut self, purpose: Purpose, path: &str, token: Option<&str>) -> Reply {
        let env: Vec<(&str, &str)> = token.map(|token| ("GH_TOKEN", token)).into_iter().collect();
        let args = [
            "api",
            "--include",
            "--method",
            "GET",
            "--hostname",
            HOST,
            path,
        ];
        let answer = gh::attempt_or_fault(&args, &env);
        if let Err(Fault::NotStarted(error)) = answer {
            return Reply::NotStarted(error.to_string());
        }
        self.sent.sent += 1;
        match purpose {
            Purpose::Account => self.sent.account_lookups += 1,
            Purpose::Listing => self.sent.listings += 1,
        }
        let answer = match answer {
            Ok(answer) => answer,
            Err(fault) => return Reply::Unanswered(fault.into_error().to_string()),
        };
        let response = Response::read(&answer.stdout);
        match Unanswered::read("GitHub's REST API", &answer) {
            Some(unanswered) => {
                if matches!(purpose, Purpose::Listing) && unanswered.rate_limit.is_some() {
                    self.limited = Some(unanswered.said.clone());
                }
                Reply::Unanswered(unanswered.said)
            }
            None if response.status.is_none() => {
                Reply::Unanswered("gh printed no HTTP response".to_owned())
            }
            None => Reply::Answered(response),
        }
    }

    /// One artifact archive's bytes. `gh` follows the redirect to the storage the bytes
    /// are in, which is no GitHub request. One of over `limit` bytes is refused.
    pub fn download(&mut self, path: &str, limit: u64) -> Result<Vec<u8>, String> {
        let args = ["api", "--method", "GET", "--hostname", HOST, path];
        let answer = gh::output_within(&args, limit);
        if !matches!(answer, Err(Fault::NotStarted(_))) {
            self.sent.sent += 1;
            self.sent.downloads += 1;
        }
        let answer = answer.map_err(|fault| fault.into_error().to_string())?;
        let Some(output) = answer else {
            return Err(format!("the archive is over {limit} bytes"));
        };
        if output.status.success() {
            return Ok(output.stdout);
        }
        let said = String::from_utf8_lossy(&output.stderr);
        let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
        let reason = format!("the download was refused: {said}");
        if said.to_lowercase().contains("rate limit") || said.contains("HTTP 429") {
            self.limited = Some(reason.clone());
        }
        Err(reason)
    }
}
