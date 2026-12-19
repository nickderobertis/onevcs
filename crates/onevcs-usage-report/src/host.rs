//! What a report needs of the program it runs in.

use std::fmt::Display;
use std::path::Path;

/// The program a report runs in: how it reaches GitHub, which repositories it knows, and
/// how its processes take turns on a file.
///
/// A report sends no request and takes no lock of its own, so every request it makes is
/// recorded where that program records its others, and two of its processes wait for each
/// other as they do everywhere else.
pub trait Host {
    /// A GitHub repository this program has checked the name of.
    type Repository: Clone;
    /// How this program says it refused something.
    type Error: Display;
    /// A lock file held exclusively until this is dropped.
    type Turn;

    /// `repository` as `OWNER/NAME`, each part of which is safe as a directory's name.
    fn slug(repository: &Self::Repository) -> &str;

    /// The refusal that gives `reason`.
    fn refusal(reason: String) -> Self::Error;

    /// Every GitHub repository this program has registered on this machine.
    fn registered(&self) -> Result<Vec<Self::Repository>, Self::Error>;

    /// Sends one `GET` of an API path, as `token` where one is given and as `gh` is signed
    /// in otherwise.
    fn get(&self, path: &str, token: Option<&str>) -> Result<Response, Unanswered>;

    /// Sends one `GET` of an API path for the bytes it leads to, refusing more than `limit`.
    fn download(&self, path: &str, limit: u64) -> Result<Vec<u8>, Unanswered>;

    /// The token of each account `gh` is signed in to, read without a request and only as
    /// far as it is asked for.
    fn signed_in_tokens(&self) -> impl Iterator<Item = String>;

    /// Makes the directory `lock` is in, then waits for the lock file itself.
    fn turn(&self, lock: &Path) -> Result<Self::Turn, Self::Error>;

    /// Replaces the file at `path` in one step, so that no reader sees part of it.
    fn replace(&self, path: &Path, contents: &str) -> Result<(), Self::Error>;
}

/// GitHub's answer to one request, whatever its status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// The HTTP status.
    pub status: u16,
    /// The `Link` header, which names the next page of a listing.
    pub link: Option<String>,
    /// The body.
    pub body: String,
}

/// Why a request came to nothing, each with what there is to say about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unanswered {
    /// `gh` would not start, so nothing was sent.
    NotSent(String),
    /// GitHub refused it for a rate limit.
    RateLimited(String),
    /// Sent, as far as can be told, and then refused, lost or unreadable.
    Failed(String),
}

impl Unanswered {
    /// What there is to say about it.
    pub(crate) fn into_reason(self) -> String {
        match self {
            Self::NotSent(reason) | Self::RateLimited(reason) | Self::Failed(reason) => reason,
        }
    }
}

impl Response {
    /// Whether this page of a listing names one after it.
    pub(crate) fn names_a_next_page(&self) -> bool {
        self.link
            .as_ref()
            .is_some_and(|link| link.contains("rel=\"next\""))
    }
}
