//! What a host says about several repositories, for at most one question to it.

use std::collections::BTreeMap;
use std::path::PathBuf;

use super::visibility::{self, Known, Learned, Reuse};
use super::{InspectManyRequest, RepositoryInspection, Visibility};
use crate::error::{Error, Result};
use crate::host_query::RepositorySlug;
use crate::ops::{self, RequiredChecksAnswer};
use crate::providers::Providers;
use crate::{gh, policy, store};

/// One identity the request names, however many of its spellings it was named by.
struct Asked {
    /// None where no host can be asked about it.
    slug: Option<RepositorySlug>,
    /// The checkout the fallback reads the default branch's name from.
    checkout: PathBuf,
    known: Known,
    required_checks: Option<RequiredChecksAnswer>,
}

/// Answer `request`: see [`inspect_repositories`](super::inspect_repositories).
pub(super) fn inspect_many(
    providers: &Providers<'_>,
    request: &InspectManyRequest,
) -> Result<Vec<RepositoryInspection>> {
    let reuse = if request.refresh {
        Reuse::Nothing
    } else {
        Reuse::Kept
    };
    let registry = store::load()?;
    let (file, source) = policy::load(&registry)?;
    let mut asked: BTreeMap<String, Asked> = BTreeMap::new();
    let mut learned: Vec<(String, Learned)> = Vec::new();
    let mut resolved = Vec::with_capacity(request.repositories.len());
    for repository in &request.repositories {
        let resolution = store::resolve(&registry, repository);
        if let Ok(resolution) = &resolution {
            if !asked.contains_key(&resolution.key) {
                let (known, recorded) =
                    visibility::known(&registry, &file, &source, &resolution.key, reuse);
                learned.extend(recorded.map(|recorded| (resolution.key.clone(), recorded)));
                // A name GitHub could not hold is asked about by nobody, which is not an
                // answer that a merge into it requires nothing.
                let (slug, required_checks) = match gh::slug(&resolution.key)
                    .map(|slug| slug.parse())
                    .transpose()
                {
                    Ok(slug) => (slug, None),
                    Err(reason) => (None, Some(RequiredChecksAnswer::Unreadable { reason })),
                };
                asked.insert(
                    resolution.key.clone(),
                    Asked {
                        slug,
                        checkout: resolution.publication.clone(),
                        known,
                        required_checks,
                    },
                );
            }
        }
        resolved.push(resolution.map(|resolution| resolution.key));
    }

    learned.extend(question(providers, &mut asked, request.required_checks));
    visibility::record(&learned)?;

    Ok(request
        .repositories
        .iter()
        .zip(resolved)
        .map(|(repository, key)| {
            let found = key.and_then(|key| {
                asked
                    .get(&key)
                    .ok_or_else(|| crate::error::invalid("the repository was not asked about"))
            });
            let (visibility, kept, required_checks) = match found {
                Ok(asked) => (
                    asked.known.visibility(),
                    matches!(asked.known, Known::Kept(_)),
                    asked
                        .required_checks
                        .clone()
                        .unwrap_or(RequiredChecksAnswer::NotHosted),
                ),
                Err(unresolved) => (
                    Visibility::Unknown,
                    false,
                    RequiredChecksAnswer::Unreadable {
                        reason: unresolved.to_string(),
                    },
                ),
            };
            RepositoryInspection {
                repository: repository.clone(),
                visibility,
                kept,
                required_checks: request.required_checks.then_some(required_checks),
            }
        })
        .collect())
}

/// Ask the host everything `asked` still wants of it, at once, and answer what is to be
/// recorded. Nothing is sent where nothing is wanted.
fn question(
    providers: &Providers<'_>,
    asked: &mut BTreeMap<String, Asked>,
    required_checks: bool,
) -> Vec<(String, Learned)> {
    let slugs_of = |wanted: &dyn Fn(&Asked) -> bool| -> Vec<(String, RepositorySlug)> {
        let hosted = asked.iter().filter(|(_, one)| wanted(one));
        hosted
            .filter_map(|(key, one)| Some((key.clone(), one.slug.clone()?)))
            .collect()
    };
    let (unseen, unseen_slugs): (Vec<_>, Vec<_>) =
        slugs_of(&|one| matches!(one.known, Known::Unasked))
            .into_iter()
            .unzip();
    let (merged, merged_slugs): (Vec<_>, Vec<_>) =
        slugs_of(&|_| required_checks).into_iter().unzip();
    if unseen.is_empty() && merged.is_empty() {
        return Vec::new();
    }
    // Said of no repository: the one request is about all of them, and its record has room
    // for one.
    let (visibilities, required) =
        match providers.hosting.ask_together(&unseen_slugs, &merged_slugs) {
            // An answer of another length says nothing about which repository is which.
            Ok((visibilities, required))
                if visibilities.len() == unseen.len() && required.len() == merged.len() =>
            {
                (visibilities, required)
            }
            Err(Error::NotImplemented { .. }) => separately(providers, asked, &unseen, &merged),
            answered => {
                let reason = match answered {
                    Err(failed) => failed.to_string(),
                    Ok(_) => "the host answered about another number of repositories than it was \
                          asked about"
                        .to_owned(),
                };
                let required = merged
                    .iter()
                    .map(|_| RequiredChecksAnswer::Unreadable {
                        reason: reason.clone(),
                    })
                    .collect();
                // Nothing was heard of any repository, so each stays unasked and unrecorded.
                (Vec::new(), required)
            }
        };
    for (key, answer) in merged.iter().zip(required) {
        if let Some(one) = asked.get_mut(key) {
            one.required_checks = Some(answer);
        }
    }
    let mut learned = Vec::new();
    for (key, answer) in unseen.into_iter().zip(visibilities) {
        let heard = visibility::heard(answer);
        if let Some(one) = asked.get_mut(&key) {
            one.known = Known::Asked(heard.visibility());
        }
        learned.extend(heard.recorded().map(|recorded| (key, recorded)));
    }
    learned
}

/// The same questions put to each repository's own host in turn, for a
/// [`Hosting`](crate::Hosting) that cannot be asked about several at once.
fn separately(
    providers: &Providers<'_>,
    asked: &BTreeMap<String, Asked>,
    unseen: &[String],
    merged: &[String],
) -> (Vec<Result<Visibility>>, Vec<RequiredChecksAnswer>) {
    eprintln!(
        "onevcs: warning: this host was asked about {} one at a time, because its `Hosting` \
         does not answer `ask_together`; one that wraps another must forward it",
        match asked.len() {
            1 => "1 repository".to_owned(),
            several => format!("{several} repositories"),
        }
    );
    let visibilities = unseen
        .iter()
        .map(|key| visibility::asked_of(providers.hosting, key))
        .collect();
    let required = merged
        .iter()
        .filter_map(|key| {
            let one = asked.get(key)?;
            Some(ops::required_checks(key, &one.checkout, providers))
        })
        .collect();
    (visibilities, required)
}
