//! Validated placement state, serialized through the additive record wire fields.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::git::ObjectId;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(try_from = "Fields", into = "Fields")]
pub(crate) enum Sealing {
    #[default]
    Shared,
    Unreleased {
        root: PathBuf,
        base: ObjectId,
        bundle: Option<Bundle>,
    },
    Released {
        root: PathBuf,
        base: ObjectId,
        commit: ObjectId,
    },
}

/// What closing an unreleased session left behind.
#[derive(Debug, Clone)]
pub(crate) struct Bundle {
    pub(crate) path: PathBuf,
    /// The commits the session held that shared space did not already have. Kept
    /// because the close removes the clone, a later attempt overwrites the bundle, and
    /// the caller may have encrypted it. `None` on a record no build wrote them to.
    pub(crate) commits: Option<Vec<ObjectId>>,
}

// These optional fields are the wire boundary, not independently mutable domain
// state. TryFrom validates their combinations before a Record can be constructed.
#[derive(Default, Serialize, Deserialize)]
struct Fields {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sealed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sealed_root: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sealed_base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    released_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sealed_bundle: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sealed_commits: Option<Vec<String>>,
}

impl TryFrom<Fields> for Sealing {
    type Error = String;

    fn try_from(fields: Fields) -> Result<Self, Self::Error> {
        let Some(root) = fields.sealed_root else {
            return if fields.sealed == Some(true)
                || fields.sealed_base.is_some()
                || fields.released_commit.is_some()
                || fields.sealed_bundle.is_some()
                || fields.sealed_commits.is_some()
            {
                Err("shared session record has sealed metadata without sealed_root".to_owned())
            } else {
                Ok(Self::Shared)
            };
        };
        if fields.sealed != Some(true) {
            return Err("sealed metadata requires sealed: true".to_owned());
        }
        if !root.is_absolute() {
            return Err("sealed_root is not an absolute path".to_owned());
        }
        let base = fields
            .sealed_base
            .as_deref()
            .and_then(ObjectId::parse)
            .ok_or_else(|| "sealed_base is not a complete commit object ID".to_owned())?;
        if fields.sealed_commits.is_some() && fields.sealed_bundle.is_none() {
            return Err("sealed_commits requires sealed_bundle".to_owned());
        }
        let commits = fields
            .sealed_commits
            .map(|commits| {
                commits
                    .iter()
                    .map(|commit| ObjectId::parse(commit))
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(|| "sealed_commits holds an incomplete commit object ID".to_owned())
            })
            .transpose()?;
        match (fields.released_commit, fields.sealed_bundle) {
            (Some(_), Some(_)) => {
                Err("released session record cannot have sealed_bundle".to_owned())
            }
            (Some(commit), None) => {
                let commit = ObjectId::parse(&commit).ok_or_else(|| {
                    "released_commit is not a complete commit object ID".to_owned()
                })?;
                Ok(Self::Released { root, base, commit })
            }
            (None, bundle) => {
                if bundle.as_ref().is_some_and(|path| {
                    !path.is_absolute() || !path.starts_with(root.join("onevcs/bundles"))
                }) {
                    return Err("sealed_bundle is outside the sealed bundle directory".to_owned());
                }
                Ok(Self::Unreleased {
                    root,
                    base,
                    bundle: bundle.map(|path| Bundle { path, commits }),
                })
            }
        }
    }
}

impl From<Sealing> for Fields {
    fn from(state: Sealing) -> Self {
        match state {
            Sealing::Shared => Self::default(),
            Sealing::Unreleased { root, base, bundle } => {
                let (path, commits) = match bundle {
                    Some(Bundle { path, commits }) => (Some(path), commits),
                    None => (None, None),
                };
                Self {
                    sealed: Some(true),
                    sealed_root: Some(root),
                    sealed_base: Some(base.as_str().to_owned()),
                    sealed_bundle: path,
                    sealed_commits: commits
                        .map(|commits| commits.into_iter().map(String::from).collect()),
                    ..Self::default()
                }
            }
            Sealing::Released { root, base, commit } => Self {
                sealed: Some(true),
                sealed_root: Some(root),
                sealed_base: Some(base.as_str().to_owned()),
                released_commit: Some(commit.as_str().to_owned()),
                ..Self::default()
            },
        }
    }
}

impl Sealing {
    pub(crate) fn root(&self) -> Option<&Path> {
        match self {
            Self::Shared => None,
            Self::Unreleased { root, .. } | Self::Released { root, .. } => Some(root),
        }
    }

    pub(crate) fn base(&self) -> Option<&str> {
        match self {
            Self::Shared => None,
            Self::Unreleased { base, .. } | Self::Released { base, .. } => Some(base.as_str()),
        }
    }

    pub(crate) fn is_released(&self) -> bool {
        matches!(self, Self::Released { .. })
    }

    pub(crate) fn bundle(&self) -> Option<&PathBuf> {
        match self {
            Self::Unreleased { bundle, .. } => bundle.as_ref().map(|bundle| &bundle.path),
            _ => None,
        }
    }

    /// The commits recorded when the session closed unreleased, where any build
    /// recorded them.
    pub(crate) fn closed_commits(&self) -> Option<&[ObjectId]> {
        match self {
            Self::Unreleased {
                bundle: Some(bundle),
                ..
            } => bundle.commits.as_deref(),
            _ => None,
        }
    }

    pub(crate) fn released_commit(&self) -> Option<&ObjectId> {
        match self {
            Self::Released { commit, .. } => Some(commit),
            _ => None,
        }
    }
}
