use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use same_file::Handle;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::catalog::{Arguments, Fields, Handler, operation};
use crate::{Error, Result, TOOLSET_VERSION, arcana, help, lexicon, pitlord};

const MAX_DOCUMENT: u64 = 1_048_576;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Configuration {
    pub bundle: Option<PathBuf>,
    pub consumer_presets: Option<PathBuf>,
    pub embedding_endpoint: Option<String>,
}

pub struct Workspace {
    pub(crate) root: PathBuf,
    pub(crate) data: PathBuf,
    pub(crate) configuration: Configuration,
    pub(crate) lock: Mutex<()>,
    pub(crate) watcher: Mutex<Option<lexicon::Watcher>>,
    root_handle: Handle,
    profile_root: PathBuf,
    profile_handle: Handle,
    authorized: Box<dyn Fn() -> bool + Send + Sync>,
}

pub struct PreparedCall {
    operation: &'static crate::Operation,
    arguments: Fields,
    approval: Option<Value>,
    save: Option<pitlord::PolicySave>,
    consumer_review: Option<Value>,
    workspace: Arc<Workspace>,
}

impl PreparedCall {
    pub fn approval(&self) -> Option<&Value> {
        self.approval.as_ref()
    }

    pub fn execute(self, approved: bool) -> Result<Value> {
        self.execute_with_cancel(approved, || false)
    }

    /// Check cancellation before dispatch and again once the workspace is available.
    pub fn execute_with_cancel(
        self,
        approved: bool,
        cancelled: impl Fn() -> bool,
    ) -> Result<Value> {
        if self.approval.is_some() && !approved {
            return Err(Error::new(
                "approval_required",
                "The operation requires approval.",
            ));
        }
        let check_cancel = || {
            if cancelled() {
                Err(Error::new(
                    "cancelled",
                    "Warlock was cancelled before execution.",
                ))
            } else {
                Ok(())
            }
        };
        check_cancel()?;
        let workspace = &self.workspace;
        workspace.check()?;
        if self.operation.handler == Handler::Watch
            && self.operation.name == "warlock_lexicon_watch_stop"
        {
            return lexicon::watch(workspace, &self.operation.name, &self.arguments);
        }
        let _guard = workspace
            .lock
            .lock()
            .map_err(|_| Error::new("local_error", "Warlock worker failed."))?;
        workspace.check()?;
        check_cancel()?;
        let name = &self.operation.name;
        let args = &self.arguments;
        if lexicon::review(workspace, name, args)? != self.consumer_review {
            return Err(Error::new(
                "approval_required",
                "The consumer definitions changed. Review and approve the updated operation.",
            ));
        }
        match self.operation.handler {
            Handler::Status => workspace.status(),
            Handler::Help => help(&Value::Object(args.clone())),
            Handler::Lexicon => lexicon::run(workspace, name, args),
            Handler::Lookup => lexicon::lookup(workspace, name, args),
            Handler::Graph => arcana::query(workspace, name, args),
            Handler::Arcana => arcana::run(workspace, name, args),
            Handler::Consumer => lexicon::consumer(workspace, name, args),
            Handler::Watch => lexicon::watch(workspace, name, args),
            Handler::Pitlord => pitlord::run(workspace, name, args),
            Handler::Save => {
                pitlord::save(workspace, args, self.save.expect("prepared policy review"))
            }
        }
    }
}

impl Workspace {
    /// Binds one explicitly selected checkout and host profile. Opening does not write state.
    pub fn open(
        checkout: &Path,
        profile: &Path,
        configuration: Configuration,
    ) -> Result<Arc<Self>> {
        Self::open_with_access(checkout, profile, configuration, || true)
    }

    /// The host's live grant is checked for tool calls and background watcher work.
    pub fn open_with_access(
        checkout: &Path,
        profile: &Path,
        configuration: Configuration,
        authorized: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Result<Arc<Self>> {
        Self::open_at(
            checkout,
            &profile.join("warlock"),
            configuration,
            authorized,
        )
    }

    /// Binds the artifact directory to an existing parent without creating it.
    pub fn open_at(
        checkout: &Path,
        data_dir: &Path,
        configuration: Configuration,
        authorized: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Result<Arc<Self>> {
        let root = directory(checkout, "Select an accessible Warlock checkout.")?;
        if !root.join(".git").exists()
            && root
                .ancestors()
                .skip(1)
                .any(|parent| parent.join(".git").exists())
        {
            return Err(Error::new(
                "setup_required",
                "Select the checkout root to authorize repository analysis.",
            ));
        }
        let data_name = data_dir.file_name().ok_or_else(|| {
            Error::new(
                "setup_required",
                "Select an absolute Warlock data directory.",
            )
        })?;
        let profile_root = directory(
            data_dir.parent().unwrap_or(Path::new("")),
            "Select an absolute Warlock data directory with an existing parent.",
        )?;
        let data = confined(&profile_root, Path::new(data_name))?;
        if data == root || data.exists() && !data.is_dir() {
            return Err(Error::new(
                "setup_required",
                "Choose a separate directory for Warlock artifacts.",
            ));
        }
        let root_handle = Handle::from_path(&root)?;
        let profile_handle = Handle::from_path(&profile_root)?;
        let workspace = Arc::new(Self {
            root,
            data,
            configuration,
            lock: Mutex::new(()),
            watcher: Mutex::new(None),
            root_handle,
            profile_root,
            profile_handle,
            authorized: Box::new(authorized),
        });
        workspace.check()?;
        Ok(workspace)
    }

    pub fn matches(&self, checkout: &Path, configuration: &Configuration) -> bool {
        checkout.canonicalize().is_ok_and(|root| root == self.root)
            && &self.configuration == configuration
            && self.check_identity().is_ok()
    }

    pub fn prepare(self: &Arc<Self>, name: &str, arguments: &Value) -> Result<PreparedCall> {
        let operation = operation(name)?;
        let fields = operation.validate(arguments)?;
        self.check()?;
        let save = (operation.handler == Handler::Save)
            .then(|| pitlord::prepare_save(self, &fields))
            .transpose()?;
        let mut effects = operation.effect.iter().cloned().collect::<Vec<_>>();
        if matches!(
            name,
            "warlock_lexicon_init"
                | "warlock_lexicon_set_languages"
                | "warlock_arcana_sync"
                | "warlock_lexicon_consumer_add"
        ) {
            effects.push("update .gitignore if required by the generated state directories".into());
        }
        if fields.enabled("save_report") {
            effects.push("write a report artifact to the profile".into());
        }
        if name == "warlock_pitlord_scan" && pitlord::uses_clippy(&fields) {
            effects.push("run Cargo Clippy in this checkout".into());
        }
        if matches!(
            name,
            "warlock_lexicon_init" | "warlock_arcana_sync" | "warlock_lexicon_consumer_add"
        ) && (fields.enabled("register_consumer") || fields.word("name") == Some("arcana"))
        {
            self.arcana_binary()?;
        }
        if matches!(
            name,
            "warlock_arcana_vectorize" | "warlock_arcana_semantic_query"
        ) {
            effects.push(format!("send the request to {}", self.endpoint()?));
        }
        let consumer_review = lexicon::review(self, name, &fields)?;
        let approval = (!effects.is_empty()).then(|| {
            let mut arguments = fields.clone();
            arguments.remove("document");
            let mut value = json!({
                "checkout": self.root,
                "effects": effects,
                "arguments": arguments,
            });
            if let Some(consumers) = &consumer_review {
                value["consumers"] = consumers.clone();
            }
            if let Some(save) = &save {
                value["target"] = json!(save.target);
                value["candidate_sha256"] = json!(digest(&save.candidate));
                value["candidate"] = fields["document"].clone();
            }
            value
        });
        Ok(PreparedCall {
            operation,
            arguments: fields,
            approval,
            save,
            consumer_review,
            workspace: Arc::clone(self),
        })
    }

    fn status(&self) -> Result<Value> {
        let state = self.state()?;
        let (config, setup) = match ::lexicon::status(&self.root) {
            Ok(status) => (
                Some(json!({
                    "enabled_languages": status.enabled_languages,
                    "detected_languages": status.detected_languages,
                    "registered_consumers": status.registered_consumers,
                })),
                if state["graph_matches_lexicon"] == true {
                    "The published snapshots are aligned."
                } else {
                    "Run warlock_arcana_sync to align the published snapshots."
                },
            ),
            Err(_) => (None, "Run warlock_lexicon_init to index the checkout."),
        };
        let adapters = self.adapters();
        Ok(json!({
            "repo": self.root,
            "versions": {"lexicon": env!("CARGO_PKG_VERSION"), "arcana": ::arcana::PROJECT_VERSION,
                "pitlord": env!("CARGO_PKG_VERSION")},
            "expected_warlock": env!("CARGO_PKG_VERSION"),
            "toolset_version": TOOLSET_VERSION,
            "state": state,
            "adapter_root": adapters.as_ref().ok(),
            "adapters_present": adapters.is_ok(),
            "embedding_configured": self.configuration.embedding_endpoint.is_some(),
            "lexicon_status": config,
            "setup": setup
        }))
    }

    pub(crate) fn state(&self) -> Result<Value> {
        let lexicon = self.current("lexicon")?;
        let arcana = self.current("arcana")?;
        Ok(
            json!({"lexicon": lexicon, "arcana": arcana, "graph_matches_lexicon": lexicon.is_some() && lexicon == arcana}),
        )
    }

    pub(crate) fn current(&self, component: &str) -> Result<Option<String>> {
        let path = confined(&self.root, Path::new(&format!(".{component}/CURRENT")))?;
        match small_file(&path) {
            Ok(data) => {
                let id = std::str::from_utf8(&data).unwrap_or("").trim();
                snapshot_digest(id)?;
                Ok(Some(id.to_owned()))
            }
            Err(e) if e.code == "missing_file" => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub(crate) fn lexicon_snapshot(&self, requested: Option<&str>) -> Result<String> {
        let id = match requested {
            Some(id) => id.to_owned(),
            None => self.current("lexicon")?.ok_or_else(|| {
                Error::new(
                    "needs_index",
                    "Initialize Lexicon before querying a published snapshot.",
                )
            })?,
        };
        let digest = snapshot_digest(&id)?;
        let snapshot = confined(
            &self.root,
            &Path::new(".lexicon/snapshots").join(format!("{digest}.json")),
        )?;
        if !snapshot.is_file() {
            return Err(Error::new(
                "missing_snapshot",
                format!("Lexicon snapshot is unavailable: {id}"),
            ));
        }
        Ok(id)
    }

    pub(crate) fn graph_snapshot(&self, requested: Option<&str>) -> Result<(String, PathBuf)> {
        let id = match requested {
            Some(id) => id.to_owned(),
            None => {
                let id = self.lexicon_snapshot(None)?;
                if self.current("arcana")?.as_deref() != Some(&id) {
                    return Err(Error::new(
                        "needs_sync",
                        "Run warlock_arcana_sync to align Arcana with Lexicon.",
                    ));
                }
                id
            }
        };
        let path = if let Some(artifact) = id.strip_prefix("artifact:") {
            if !artifact.starts_with("graph-") || artifact.contains('/') {
                return Err(Error::new(
                    "invalid_snapshot",
                    "Use the standalone graph ID returned by Warlock.",
                ));
            }
            confined(
                &self.data,
                &Path::new("artifacts")
                    .join(artifact)
                    .join("snapshot/repository.manifest"),
            )?
        } else {
            let digest = snapshot_digest(&id)?;
            confined(
                &self.root,
                &Path::new(".arcana/snapshots")
                    .join(digest)
                    .join("repository.manifest"),
            )?
        };
        if !path.is_file() {
            return Err(Error::new(
                "missing_snapshot",
                format!("Arcana snapshot is unavailable: {id}"),
            ));
        }
        Ok((id, path.parent().expect("manifest has parent").to_owned()))
    }

    pub(crate) fn file(&self, value: &str) -> Result<PathBuf> {
        let path = if let Some(id) = value.strip_prefix("artifact:") {
            confined(&self.data, &Path::new("artifacts").join(relative(id)?))?
        } else {
            confined(&self.root, relative(value)?)?
        };
        if !path.is_file() {
            return Err(Error::new(
                "missing_file",
                format!("File is missing: {value}"),
            ));
        }
        Ok(path)
    }

    pub(crate) fn artifact_dir(&self, prefix: &str) -> Result<tempfile::TempDir> {
        let root = confined(&self.data, Path::new("artifacts"))?;
        fs::create_dir_all(&root)?;
        Ok(tempfile::Builder::new().prefix(prefix).tempdir_in(root)?)
    }

    pub(crate) fn artifact(&self, path: &Path) -> Value {
        let relative = path
            .strip_prefix(self.data.join("artifacts"))
            .expect("owned artifact");
        json!({"id": format!("artifact:{}", relative.to_string_lossy().replace('\\', "/")), "path": path})
    }

    pub(crate) fn adapters(&self) -> Result<PathBuf> {
        let root = self.configuration.bundle.as_deref().ok_or_else(|| {
            Error::new(
                "setup_required",
                "Set the profile's Warlock bundle directory.",
            )
        })?;
        let root = directory(root, "Select an installed Warlock bundle.")?;
        directory(
            &confined(&root, Path::new("adapters"))?,
            "The Warlock bundle has no adapters directory.",
        )
    }

    pub(crate) fn arcana_binary(&self) -> Result<PathBuf> {
        let root = directory(
            self.configuration
                .bundle
                .as_deref()
                .unwrap_or(Path::new("")),
            "Set a matching Warlock bundle to register the Arcana consumer.",
        )?;
        let executable = if cfg!(windows) {
            "bin/arcana.exe"
        } else {
            "bin/arcana"
        };
        let path = confined(&root, Path::new(executable))?;
        if !path.is_file() {
            return Err(Error::new(
                "setup_required",
                "The Warlock bundle has no Arcana executable.",
            ));
        }
        Ok(path)
    }

    pub(crate) fn endpoint(&self) -> Result<&str> {
        let configured = self
            .configuration
            .embedding_endpoint
            .as_deref()
            .ok_or_else(|| {
                Error::new(
                    "setup_required",
                    "Configure an embedding endpoint in the Warlock profile settings.",
                )
            })?;
        let url = url::Url::parse(configured).map_err(|e| Error::new("invalid_config", e))?;
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || url.query().is_some()
        {
            return Err(Error::new(
                "invalid_config",
                "Use an HTTP or HTTPS embedding endpoint without credentials, query, or fragment.",
            ));
        }
        Ok(configured)
    }

    pub(crate) fn check(&self) -> Result<()> {
        self.check_identity()?;
        if !(self.authorized)() {
            return Err(Error::new(
                "approval_required",
                "The host revoked this Warlock checkout grant.",
            ));
        }
        let data_name = self
            .data
            .file_name()
            .expect("validated Warlock data directory");
        confined(&self.profile_root, &Path::new(data_name).join("artifacts"))?;
        if ::lexicon::state_root(&self.root) != self.root.join(".lexicon") {
            return Err(Error::new(
                "unsafe_state",
                "The gateway must use checkout-local Lexicon state.",
            ));
        }
        for path in [
            ".gitignore",
            ".lexicon/config.json",
            ".lexicon/CURRENT",
            ".lexicon/LOCK",
            ".lexicon/snapshots",
            ".lexicon/objects",
            ".lexicon/topology",
            ".lexicon/consumers",
            ".lexicon/consumer-state",
            ".lexicon/repo",
            ".arcana/CURRENT",
            ".arcana/LOCK",
            ".arcana/snapshots",
            ".arcana/vectors",
            ".arcana/vector-cache",
        ] {
            confined(&self.root, Path::new(path))?;
        }
        Ok(())
    }

    fn check_identity(&self) -> Result<()> {
        for (path, handle) in [
            (&self.root, &self.root_handle),
            (&self.profile_root, &self.profile_handle),
        ] {
            if !Handle::from_path(path).is_ok_and(|live| &live == handle) {
                return Err(Error::new(
                    "changed_workspace",
                    "The approved checkout or profile directory was replaced.",
                ));
            }
        }
        Ok(())
    }
}

fn directory(path: &Path, message: &str) -> Result<PathBuf> {
    if path.is_absolute()
        && let Ok(path) = path.canonicalize()
        && path.is_dir()
    {
        return Ok(path);
    }
    Err(Error::new("setup_required", message))
}

pub(crate) fn relative(value: &str) -> Result<&Path> {
    let path = Path::new(value);
    if value.is_empty()
        || value.contains([':', '\\'])
        || !path
            .components()
            .all(|piece| matches!(piece, Component::Normal(_) | Component::CurDir))
    {
        return Err(Error::new(
            "invalid_path",
            "Use a checkout-relative path with forward slashes.",
        ));
    }
    Ok(path)
}

/// Checks each existing prefix so intermediate symlinks and reparse points are rejected.
pub(crate) fn confined(root: &Path, relative: &Path) -> Result<PathBuf> {
    let mut candidate = root.to_owned();
    for component in relative.components() {
        match component {
            Component::Normal(piece) => candidate.push(piece),
            Component::CurDir => continue,
            _ => {
                return Err(Error::new(
                    "invalid_path",
                    "Path is outside the approved root.",
                ));
            }
        }
        match fs::symlink_metadata(&candidate) {
            Ok(info) if info.file_type().is_symlink() || candidate.canonicalize()? != candidate => {
                return Err(Error::new(
                    "invalid_path",
                    format!(
                        "Path redirects outside its expected location: {}",
                        candidate.display()
                    ),
                ));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(candidate)
}

pub(crate) fn snapshot_digest(id: &str) -> Result<&str> {
    id.strip_prefix("sha256:")
        .filter(|hex| {
            hex.len() == 64
                && hex
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .ok_or_else(|| Error::new("invalid_snapshot", "Use a published sha256 snapshot ID."))
}

pub(crate) fn small_file(path: &Path) -> Result<Vec<u8>> {
    let file_error = |e: std::io::Error| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::new("missing_file", e)
        } else {
            e.into()
        }
    };
    if !fs::metadata(path).map_err(file_error)?.is_file() {
        return Err(Error::new("invalid_path", "Expected a regular file."));
    }
    let open = File::open(path).map_err(file_error)?;
    if !open.metadata()?.is_file() {
        return Err(Error::new("invalid_path", "Expected a regular file."));
    }
    let mut data = Vec::new();
    open.take(MAX_DOCUMENT + 1).read_to_end(&mut data)?;
    check_document(data)
}

pub(crate) fn check_document(data: Vec<u8>) -> Result<Vec<u8>> {
    if data.len() as u64 > MAX_DOCUMENT {
        return Err(Error::new(
            "limit_exceeded",
            "The document exceeds the 1 MiB limit.",
        ));
    }
    Ok(data)
}

pub(crate) fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
