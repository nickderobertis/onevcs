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
        bundle: Option<PathBuf>,
    },
    Released {
        root: PathBuf,
        base: ObjectId,
        commit: ObjectId,
    },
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
}

impl TryFrom<Fields> for Sealing {
    type Error = String;

    fn try_from(fields: Fields) -> Result<Self, Self::Error> {
        let Some(root) = fields.sealed_root else {
            return if fields.sealed == Some(true)
                || fields.sealed_base.is_some()
                || fields.released_commit.is_some()
                || fields.sealed_bundle.is_some()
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
                Ok(Self::Unreleased { root, base, bundle })
            }
        }
    }
}

impl From<Sealing> for Fields {
    fn from(state: Sealing) -> Self {
        match state {
            Sealing::Shared => Self::default(),
            Sealing::Unreleased { root, base, bundle } => Self {
                sealed: Some(true),
                sealed_root: Some(root),
                sealed_base: Some(base.as_str().to_owned()),
                sealed_bundle: bundle,
                ..Self::default()
            },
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
            Self::Unreleased { bundle, .. } => bundle.as_ref(),
            _ => None,
        }
    }
}
