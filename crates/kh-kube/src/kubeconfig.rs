//! Kubeconfig writes for [manage](../../../intent/manage/spec.md) M10–M11, following
//! kubectl's rules for a merged `KUBECONFIG`. Files round-trip as untyped YAML so no
//! field is lost; each write is atomic and keeps the file's mode.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::error::{ErrorKind, KhError};

/// M10: makes `context` kubectl's current context, like `kubectl config use-context`.
pub fn use_context(context: &str) -> Result<(), KhError> {
    // kubectl writes it to its default file; that file is also first in the merge.
    let path = default_file(&kubeconfig_files());
    let mut doc = read_doc(&path)?.unwrap_or_else(empty_config);
    set_current(&mut doc, context);
    write_doc(&path, &doc)
}

/// M11: removes `context` from every file that defines it, like
/// `kubectl config delete-context`. Clusters and users stay.
pub fn delete_context(context: &str) -> Result<(), KhError> {
    let mut found = false;
    for path in kubeconfig_files() {
        if let Some(mut doc) = read_doc(&path)?
            && remove_context(&mut doc, context)
        {
            write_doc(&path, &doc)?;
            found = true;
        }
    }
    if found {
        Ok(())
    } else {
        Err(KhError::new(
            ErrorKind::Config,
            format!("Context {context} isn't in the kubeconfig."),
        ))
    }
}

/// The files R1 reads: `KUBECONFIG` (split, empty parts skipped) or `~/.kube/config`.
fn kubeconfig_files() -> Vec<PathBuf> {
    files_from(
        std::env::var_os("KUBECONFIG"),
        std::env::var_os("HOME").map(PathBuf::from),
    )
}

fn files_from(env: Option<std::ffi::OsString>, home: Option<PathBuf>) -> Vec<PathBuf> {
    let from_env: Vec<PathBuf> = env
        .map(|v| {
            std::env::split_paths(&v)
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        })
        .unwrap_or_default();
    if !from_env.is_empty() {
        return from_env;
    }
    home.map(|h| vec![h.join(".kube").join("config")])
        .unwrap_or_default()
}

/// kubectl's default file: the only one, else the first that exists, else the last.
fn default_file(files: &[PathBuf]) -> PathBuf {
    files
        .iter()
        .find(|p| files.len() == 1 || p.exists())
        .or(files.last())
        .cloned()
        .unwrap_or_else(|| PathBuf::from(".kube/config"))
}

fn empty_config() -> Value {
    serde_json::json!({"apiVersion": "v1", "kind": "Config"})
}

fn set_current(doc: &mut Value, context: &str) {
    if let Some(m) = doc.as_object_mut() {
        m.insert("current-context".into(), Value::String(context.into()));
    }
}

/// Returns whether anything changed. Clears `current-context` if it named `context`.
fn remove_context(doc: &mut Value, context: &str) -> bool {
    let Some(m) = doc.as_object_mut() else {
        return false;
    };
    let mut changed = false;
    if let Some(list) = m.get_mut("contexts").and_then(Value::as_array_mut) {
        let before = list.len();
        list.retain(|c| c.get("name").and_then(Value::as_str) != Some(context));
        changed = list.len() != before;
    }
    if changed && m.get("current-context").and_then(Value::as_str) == Some(context) {
        m.insert("current-context".into(), Value::String(String::new()));
    }
    changed
}

/// `None` if the file doesn't exist. An empty file reads as an empty config.
fn read_doc(path: &Path) -> Result<Option<Value>, KhError> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_error(path, &e)),
    };
    if text.trim().is_empty() {
        return Ok(Some(empty_config()));
    }
    serde_saphyr::from_str(&text).map(Some).map_err(|e| {
        KhError::new(
            ErrorKind::Config,
            format!("{} doesn't parse: {e}", path.display()),
        )
    })
}

/// Writes beside the real file (through symlinks), then renames it into place.
fn write_doc(path: &Path, doc: &Value) -> Result<(), KhError> {
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = target.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| io_error(dir, &e))?;
    let text =
        serde_saphyr::to_string(doc).map_err(|e| KhError::new(ErrorKind::Config, e.to_string()))?;
    let file_name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config".into());
    let tmp = dir.join(format!(".{file_name}.kubehuman-{}", std::process::id()));
    let res = (|| {
        use std::io::Write as _;
        let mut f = std::fs::File::create(&tmp)?;
        set_mode(&f, &target)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, &target)
    })();
    if let Err(e) = res {
        let _ = std::fs::remove_file(&tmp);
        return Err(io_error(&target, &e));
    }
    Ok(())
}

/// Keeps the original file's mode; a new file is private (0600), like kubectl's.
#[cfg(unix)]
fn set_mode(f: &std::fs::File, target: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = std::fs::metadata(target)
        .map(|m| m.permissions().mode() & 0o7777)
        .unwrap_or(0o600);
    f.set_permissions(std::fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_: &std::fs::File, _: &Path) -> std::io::Result<()> {
    Ok(())
}

fn io_error(path: &Path, e: &std::io::Error) -> KhError {
    KhError::new(ErrorKind::Config, format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc() -> Value {
        json!({
            "apiVersion": "v1",
            "kind": "Config",
            "clusters": [{"name": "c1", "cluster": {"server": "https://a"}}],
            "contexts": [
                {"name": "dev", "context": {"cluster": "c1", "user": "u"}},
                {"name": "prod", "context": {"cluster": "c1", "user": "u"}}
            ],
            "current-context": "prod",
            "users": [{"name": "u", "user": {"token": "t"}}]
        })
    }

    #[test]
    fn removes_only_the_context_and_clears_current() {
        let mut d = doc();
        assert!(remove_context(&mut d, "prod"));
        assert_eq!(d["contexts"].as_array().unwrap().len(), 1);
        assert_eq!(d["contexts"][0]["name"], "dev");
        assert_eq!(d["current-context"], "");
        assert_eq!(d["clusters"], doc()["clusters"]);
        assert_eq!(d["users"], doc()["users"]);
        assert!(!remove_context(&mut d, "missing"));
    }

    #[test]
    fn keeps_current_when_another_context_is_removed() {
        let mut d = doc();
        assert!(remove_context(&mut d, "dev"));
        assert_eq!(d["current-context"], "prod");
    }

    #[test]
    fn files_follow_kubeconfig_env() {
        let home = Some(PathBuf::from("/h"));
        assert_eq!(
            files_from(None, home.clone()),
            vec![PathBuf::from("/h/.kube/config")]
        );
        assert_eq!(
            files_from(Some("/a::/b".into()), home.clone()),
            vec![PathBuf::from("/a"), PathBuf::from("/b")]
        );
        assert_eq!(
            files_from(Some("".into()), home),
            vec![PathBuf::from("/h/.kube/config")]
        );
    }

    #[test]
    fn default_file_rules() {
        let dir = std::env::temp_dir().join(format!("kh-kc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a"), dir.join("b"));
        assert_eq!(default_file(std::slice::from_ref(&a)), a);
        assert_eq!(default_file(&[a.clone(), b.clone()]), b);
        std::fs::write(&a, "").unwrap();
        assert_eq!(default_file(&[a.clone(), b.clone()]), a);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn write_round_trips_and_keeps_mode() {
        let dir = std::env::temp_dir().join(format!("kh-kw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config");
        std::fs::write(&path, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let mut d = doc();
        set_current(&mut d, "dev");
        write_doc(&path, &d).unwrap();
        assert_eq!(read_doc(&path).unwrap().unwrap(), d);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
