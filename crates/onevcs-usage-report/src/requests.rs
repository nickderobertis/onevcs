//! Every request a report sends, counted where it is sent and stopped at the ceiling.

use serde::Serialize;

use super::{Host, Response, Unanswered};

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

/// Sends a report's requests through its host.
#[derive(Debug)]
pub(super) struct Requests<'h, H> {
    host: &'h H,
    sent: Sent,
    /// Why no further CI request is sent: GitHub refused one for its rate limit.
    limited: Option<String>,
}

impl<'h, H: Host> Requests<'h, H> {
    pub fn new(host: &'h H) -> Self {
        Self {
            host,
            sent: Sent::default(),
            limited: None,
        }
    }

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
    pub fn get(
        &mut self,
        purpose: Purpose,
        path: &str,
        token: Option<&str>,
    ) -> Result<Response, Unanswered> {
        let answer = self.host.get(path, token);
        if matches!(answer, Err(Unanswered::NotSent(_))) {
            return answer;
        }
        self.sent.sent += 1;
        match purpose {
            Purpose::Account => self.sent.account_lookups += 1,
            Purpose::Listing => {
                self.sent.listings += 1;
                self.note_limit(&answer);
            }
        }
        answer
    }

    /// One artifact archive's bytes. `gh` follows the redirect to the storage the bytes
    /// are in, which is no GitHub request. One of over `limit` bytes is refused.
    pub fn download(&mut self, path: &str, limit: u64) -> Result<Vec<u8>, Unanswered> {
        let answer = self.host.download(path, limit);
        if !matches!(answer, Err(Unanswered::NotSent(_))) {
            self.sent.sent += 1;
            self.sent.downloads += 1;
        }
        self.note_limit(&answer);
        answer
    }

    /// Stops the CI requests after one GitHub refused for its rate limit.
    fn note_limit<T>(&mut self, answer: &Result<T, Unanswered>) {
        if let Err(Unanswered::RateLimited(said)) = answer {
            self.limited = Some(said.clone());
        }
    }
}
