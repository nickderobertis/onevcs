//! Reading a private repository's committed manifests and term declaration.
//!
//! The declaration is whichever of `privateterms::FILE_NAMES` the commit holds at its
//! root — two of them is ambiguous and refused — read by `privateterms::parse` as a
//! repository level, so its model and both encodings are the crate's and only where it
//! is read from is this module's.
//!
//! Everything is read out of the commit the checkout's `HEAD` names, through git's
//! object store: a file somebody is editing, has not added, or has ignored is never
//! read, so what a check derives is what the repository has committed and nothing a
//! dirty worktree happens to say.
//!
//! Supported, and nothing else:
//!
//! - `Cargo.toml`: `[package].name`, and every `[workspace].members` entry's own
//!   `Cargo.toml` `[package].name`;
//! - `package.json`: `name`, and every `workspaces` entry's (an array, or an object's
//!   `packages` array) own `package.json` `name` — a scoped `@scope/name` also yields
//!   `name`;
//! - `pyproject.toml`: `[project].name` and `[tool.poetry].name`.
//!
//! A member entry may use `*` within a path segment. A member named literally whose
//! manifest is not committed, and any manifest that does not parse, is refused: a
//! required declaration that cannot be read never reads as one that declares nothing.
//!
//! A member that is a git submodule, or lies inside one, is read from the commit its
//! gitlink records, out of the submodule's own repository as the registered checkout
//! holds it — never its worktree, and never fetched. A submodule that is not
//! initialized, or whose repository lacks that commit, is refused whether a literal
//! entry or a glob reached it, since skipping it would drop its package names
//! silently. Nested workspaces in a member's own manifest are not followed.

use std::collections::BTreeSet;
use std::path::Path;
use std::rc::Rc;

use privateterms::{Format, LevelKind, FILE_NAMES};

use super::{PrivateTerms, TermSource};

/// A failure, in words that can quote a path git names or what a manifest declares.
pub type Failure = String;

/// Why a committed tree could not be read for its terms, split by whether the words
/// for it can carry a locator.
#[derive(Debug)]
pub enum SourceFailure {
    /// The committed declaration is refused: its file's fixed name and the
    /// `privateterms` crate's own words, which name no content and no path.
    Declaration(String),
    /// Anything else — git, a manifest — in words that can quote a path, a member
    /// pattern or a manifest's content, so a diagnostic says only that it happened.
    Unreadable(Failure),
}

impl SourceFailure {
    /// The words of the failure, for a caller of the library that asked about one
    /// repository itself.
    pub fn into_words(self) -> String {
        match self {
            SourceFailure::Declaration(words) | SourceFailure::Unreadable(words) => words,
        }
    }
}

/// The term source a registered checkout's committed tree describes.
pub fn committed_source(checkout: &Path, identity: &str) -> Result<TermSource, SourceFailure> {
    let (owner, name) = parts(identity);
    let unreadable = SourceFailure::Unreadable;
    let repository = git2::Repository::open(checkout).map_err(|error| {
        unreadable(format!(
            "the checkout is not a readable repository: {error}"
        ))
    })?;
    let tree = match repository.head() {
        Ok(head) => Some(
            head.peel_to_tree()
                .map_err(|error| unreadable(format!("HEAD names no readable tree: {error}")))?,
        ),
        Err(error)
            if error.code() == git2::ErrorCode::UnbornBranch
                || error.code() == git2::ErrorCode::NotFound =>
        {
            None
        }
        Err(error) => return Err(unreadable(format!("HEAD cannot be read: {error}"))),
    };
    let mut packages = BTreeSet::new();
    let mut declaration = None;
    if let Some(tree) = &tree {
        let committed = Committed {
            repository: &repository,
            tree,
        };
        cargo(&committed, &mut packages).map_err(unreadable)?;
        npm(&committed, &mut packages).map_err(unreadable)?;
        python(&committed, &mut packages).map_err(unreadable)?;
        declaration = committed_declaration(&committed)?;
    }
    Ok(TermSource {
        identity: identity.to_owned(),
        owner,
        name,
        packages,
        declaration,
    })
}

/// The owner and bare name an identity key spells: `host/owner/name`, or a local
/// path's last segment as a name with no owner.
fn parts(identity: &str) -> (Option<String>, String) {
    let normalized = crate::store::normalize(identity);
    match normalized.hosted {
        Some(hosted) => (Some(hosted.owner), hosted.name),
        None => {
            let name = Path::new(&normalized.key)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            (None, name)
        }
    }
}

/// The committed declaration of the checkout at `checkout`, read out of the commit its
/// `HEAD` names, or `None` where it has none or no commit.
pub fn committed_declaration_at(checkout: &Path) -> Result<Option<PrivateTerms>, SourceFailure> {
    let unreadable = SourceFailure::Unreadable;
    let repository = git2::Repository::open(checkout).map_err(|error| {
        unreadable(format!(
            "the checkout is not a readable repository: {error}"
        ))
    })?;
    let tree = match repository.head() {
        Ok(head) => head
            .peel_to_tree()
            .map_err(|error| unreadable(format!("HEAD names no readable tree: {error}")))?,
        Err(error)
            if error.code() == git2::ErrorCode::UnbornBranch
                || error.code() == git2::ErrorCode::NotFound =>
        {
            return Ok(None)
        }
        Err(error) => return Err(unreadable(format!("HEAD cannot be read: {error}"))),
    };
    committed_declaration(&Committed {
        repository: &repository,
        tree: &tree,
    })
}

/// The repository's committed declaration, under whichever of the crate's file names
/// the commit holds, or `None` where it holds none. A failure names the file and the
/// problem, and never what it declares.
fn committed_declaration(committed: &Committed<'_>) -> Result<Option<PrivateTerms>, SourceFailure> {
    let mut present = Vec::new();
    for name in FILE_NAMES {
        if let Some(bytes) = committed.bytes(name).map_err(SourceFailure::Unreadable)? {
            present.push((name, bytes));
        }
    }
    let (name, bytes) = match present.len() {
        0 => return Ok(None),
        1 => present.remove(0),
        _ => {
            return Err(SourceFailure::Declaration(
                "more than one private-terms declaration is committed at the root, so which \
                 applies is ambiguous (ambiguous-files)"
                    .to_owned(),
            ))
        }
    };
    let format = if name.ends_with(".toml") {
        Format::Toml
    } else {
        Format::Yaml
    };
    privateterms::parse(&bytes, format, LevelKind::Repository)
        .map(Some)
        .map_err(|refused| {
            SourceFailure::Declaration(format!("the committed {name} is refused: {refused}"))
        })
}

/// One commit's tree, read file by file.
struct Committed<'r> {
    repository: &'r git2::Repository,
    tree: &'r git2::Tree<'r>,
}

impl Committed<'_> {
    /// The committed text at `path`, or `None` where nothing is committed there.
    fn text(&self, path: &str) -> Result<Option<String>, Failure> {
        self.bytes(path)?
            .map(|bytes| String::from_utf8(bytes).map_err(|_| format!("{path} is not UTF-8")))
            .transpose()
    }

    /// The committed bytes at `path`, or `None` where nothing is committed there.
    fn bytes(&self, path: &str) -> Result<Option<Vec<u8>>, Failure> {
        let entry = match self.tree.get_path(Path::new(path)) {
            Ok(entry) => entry,
            Err(error) if error.code() == git2::ErrorCode::NotFound => return Ok(None),
            Err(error) => return Err(format!("{path} cannot be read: {error}")),
        };
        let blob = entry
            .to_object(self.repository)
            .and_then(|object| object.peel_to_blob())
            .map_err(|error| format!("{path} is not a readable file: {error}"))?;
        Ok(Some(blob.content().to_vec()))
    }

    /// Every committed directory a member pattern names that `excluded` does not. A
    /// segment that names a gitlink is followed into the commit it records, read out of
    /// the submodule's own repository as the registered checkout holds it — after the
    /// exclusion, so an excluded submodule is never opened.
    fn expand(&self, pattern: &str, excluded: &[String]) -> Result<Vec<Directory>, Failure> {
        let normalized = member_path(pattern)
            .ok_or_else(|| format!("member pattern {pattern:?} is not inside the repository"))?;
        let root = Directory {
            path: String::new(),
            repository: None,
            within: String::new(),
            tree: self.tree.id(),
        };
        if normalized.is_empty() {
            return Ok(vec![root]);
        }
        let mut found = vec![root];
        let segments: Vec<&str> = normalized.split('/').collect();
        for (depth, segment) in segments.iter().enumerate() {
            let last = depth + 1 == segments.len();
            let mut next = Vec::new();
            for directory in &found {
                let repository = directory.repository(self.repository);
                let tree = repository
                    .find_tree(directory.tree)
                    .map_err(|error| format!("{} cannot be read: {error}", directory.path))?;
                for entry in tree.iter() {
                    let Ok(name) = entry.name() else { continue };
                    if !crate::policy::glob(segment, name)
                        || (last && excluded.contains(&directory.child(name)))
                    {
                        continue;
                    }
                    let child = match entry.kind() {
                        Some(git2::ObjectType::Tree) => Directory {
                            path: directory.child(name),
                            repository: directory.repository.clone(),
                            within: join(&directory.within, name),
                            tree: entry.id(),
                        },
                        Some(git2::ObjectType::Commit) => {
                            directory.submodule(repository, name, entry.id())?
                        }
                        _ => continue,
                    };
                    next.push(child);
                }
            }
            found = next;
        }
        Ok(found)
    }

    /// Each member's manifest text: a literal member must have one, and a glob takes
    /// what it finds. A directory `excluded` names is no member.
    fn members(
        &self,
        patterns: &[String],
        excluded: &[String],
        manifest: &str,
    ) -> Result<Vec<String>, Failure> {
        let excluded: Vec<String> = excluded
            .iter()
            .map(|path| {
                member_path(path)
                    .ok_or_else(|| format!("exclude pattern {path:?} is not inside the repository"))
            })
            .collect::<Result<_, _>>()?;
        let mut texts = Vec::new();
        for pattern in patterns {
            let literal = !pattern.contains('*');
            if literal && member_path(pattern).is_some_and(|path| excluded.contains(&path)) {
                continue;
            }
            let directories = self.expand(pattern, &excluded)?;
            if literal && directories.is_empty() {
                return Err(format!("member {pattern:?} is not committed"));
            }
            for directory in directories {
                let path = directory.child(manifest);
                match directory.text(self.repository, manifest, &path)? {
                    Some(text) => texts.push(text),
                    None if literal => return Err(format!("{path} is not committed")),
                    None => {}
                }
            }
        }
        Ok(texts)
    }
}

/// A committed directory a member pattern reached, and the repository whose object
/// store holds its tree: the checkout's own, or a submodule's.
struct Directory {
    /// The path from the checkout's root.
    path: String,
    /// The submodule repository holding `tree`, or `None` for the checkout's own.
    repository: Option<Rc<git2::Repository>>,
    /// The path from the root of the repository holding `tree`.
    within: String,
    tree: git2::Oid,
}

impl Directory {
    fn repository<'r>(&'r self, checkout: &'r git2::Repository) -> &'r git2::Repository {
        self.repository.as_deref().unwrap_or(checkout)
    }

    fn child(&self, name: &str) -> String {
        join(&self.path, name)
    }

    /// The directory a gitlink `name` in this one records: the tree of `commit`, read
    /// out of the submodule's repository. A submodule the checkout has not initialized,
    /// or whose repository lacks the commit, is refused — never fetched, never skipped.
    fn submodule(
        &self,
        repository: &git2::Repository,
        name: &str,
        commit: git2::Oid,
    ) -> Result<Directory, Failure> {
        let path = self.child(name);
        let within = join(&self.within, name);
        let missing = |why: String| {
            format!(
                "{path} is a submodule whose recorded commit {commit} is not available in                  the checkout ({why}); run `git submodule update --init` in the registered                  checkout"
            )
        };
        let submodule = repository
            .find_submodule(&within)
            .and_then(|submodule| submodule.open())
            .map_err(|error| missing(format!("its repository is not present: {error}")))?;
        let tree = submodule
            .find_commit(commit)
            .and_then(|found| found.tree())
            .map_err(|error| missing(format!("its repository does not hold it: {error}")))?
            .id();
        Ok(Directory {
            path,
            repository: Some(Rc::new(submodule)),
            within: String::new(),
            tree,
        })
    }

    /// The committed text of the file `name` directly in this directory, quoted as
    /// `path`, or `None` where nothing is committed there.
    fn text(
        &self,
        checkout: &git2::Repository,
        name: &str,
        path: &str,
    ) -> Result<Option<String>, Failure> {
        let repository = self.repository(checkout);
        let tree = repository
            .find_tree(self.tree)
            .map_err(|error| format!("{} cannot be read: {error}", self.path))?;
        let Some(entry) = tree.get_name(name) else {
            return Ok(None);
        };
        let blob = entry
            .to_object(repository)
            .and_then(|object| object.peel_to_blob())
            .map_err(|error| format!("{path} is not a readable file: {error}"))?;
        String::from_utf8(blob.content().to_vec())
            .map(Some)
            .map_err(|_| format!("{path} is not UTF-8"))
    }
}

fn join(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}/{name}")
    }
}

/// Normalize relative member paths without consulting the worktree. An empty
/// normalized path names the root only when the input explicitly names it.
fn member_path(pattern: &str) -> Option<String> {
    // Windows paths rooted without a drive are not absolute, but still cannot
    // name a member relative to the committed repository tree.
    if pattern.is_empty() || Path::new(pattern).has_root() {
        return None;
    }
    let segments: Vec<_> = pattern
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect();
    if segments.contains(&"..") {
        return None;
    }
    Some(segments.join("/"))
}

fn toml_table(path: &str, text: &str) -> Result<toml::Table, Failure> {
    text.parse::<toml::Table>()
        .map_err(|error| format!("{path} does not parse: {}", error.message()))
}

fn string_at<'t>(table: &'t toml::Table, path: &[&str]) -> Option<&'t str> {
    let (last, parents) = path.split_last()?;
    let mut node = table;
    for key in parents {
        node = node.get(*key)?.as_table()?;
    }
    node.get(*last)?.as_str()
}

fn strings(value: Option<&toml::Value>, what: &str) -> Result<Vec<String>, Failure> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let array = value
        .as_array()
        .ok_or_else(|| format!("{what} is not an array"))?;
    array
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("{what} holds something that is not a string"))
        })
        .collect()
}

fn cargo(committed: &Committed<'_>, packages: &mut BTreeSet<String>) -> Result<(), Failure> {
    let Some(text) = committed.text("Cargo.toml")? else {
        return Ok(());
    };
    let root = toml_table("Cargo.toml", &text)?;
    if let Some(name) = string_at(&root, &["package", "name"]) {
        packages.insert(name.to_owned());
    }
    let workspace = root.get("workspace").and_then(toml::Value::as_table);
    let members = strings(
        workspace.and_then(|w| w.get("members")),
        "Cargo.toml [workspace].members",
    )?;
    let excluded = strings(
        workspace.and_then(|w| w.get("exclude")),
        "Cargo.toml [workspace].exclude",
    )?;
    for text in committed.members(&members, &excluded, "Cargo.toml")? {
        let member = toml_table("a workspace member's Cargo.toml", &text)?;
        if let Some(name) = string_at(&member, &["package", "name"]) {
            packages.insert(name.to_owned());
        }
    }
    Ok(())
}

fn npm_name(name: &str, packages: &mut BTreeSet<String>) {
    packages.insert(name.to_owned());
    if let Some((_, bare)) = name.strip_prefix('@').and_then(|rest| rest.split_once('/')) {
        packages.insert(bare.to_owned());
    }
}

fn npm(committed: &Committed<'_>, packages: &mut BTreeSet<String>) -> Result<(), Failure> {
    let Some(text) = committed.text("package.json")? else {
        return Ok(());
    };
    let root: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| format!("package.json does not parse: {error}"))?;
    if let Some(name) = root.get("name").and_then(serde_json::Value::as_str) {
        npm_name(name, packages);
    }
    let workspaces = match root.get("workspaces") {
        None => Vec::new(),
        Some(serde_json::Value::Array(entries)) => entries.clone(),
        Some(serde_json::Value::Object(object)) => match object.get("packages") {
            None => Vec::new(),
            Some(serde_json::Value::Array(entries)) => entries.clone(),
            Some(_) => return Err("package.json workspaces.packages is not an array".to_owned()),
        },
        Some(_) => return Err("package.json workspaces is not an array or object".to_owned()),
    };
    let patterns = workspaces
        .iter()
        .map(|entry| {
            entry
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| "package.json workspaces holds a non-string".to_owned())
        })
        .collect::<Result<Vec<String>, Failure>>()?;
    for text in committed.members(&patterns, &[], "package.json")? {
        let member: serde_json::Value = serde_json::from_str(&text)
            .map_err(|error| format!("a workspace's package.json does not parse: {error}"))?;
        if let Some(name) = member.get("name").and_then(serde_json::Value::as_str) {
            npm_name(name, packages);
        }
    }
    Ok(())
}

fn python(committed: &Committed<'_>, packages: &mut BTreeSet<String>) -> Result<(), Failure> {
    let Some(text) = committed.text("pyproject.toml")? else {
        return Ok(());
    };
    let root = toml_table("pyproject.toml", &text)?;
    for path in [&["project", "name"][..], &["tool", "poetry", "name"][..]] {
        if let Some(name) = string_at(&root, path) {
            packages.insert(name.to_owned());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::member_path;

    #[test]
    fn member_paths_normalize_root_and_nested_spellings_without_accepting_escape() {
        for pattern in [".", "./", "././"] {
            assert_eq!(member_path(pattern), Some(String::new()));
        }
        for pattern in ["nested", "./nested/", "././nested/./"] {
            assert_eq!(member_path(pattern), Some("nested".into()));
        }
        assert_eq!(member_path("./crates/*/"), Some("crates/*".into()));
        for pattern in ["", "..", "../outside", "nested/../outside", "/outside", "/"] {
            assert_eq!(member_path(pattern), None);
        }
        #[cfg(windows)]
        for pattern in [r"\outside", r"C:\outside", r"\\server\share\outside"] {
            assert_eq!(member_path(pattern), None);
        }
    }
}
