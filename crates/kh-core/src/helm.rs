//! Helm releases read from their Secrets ([helm spec](../../../intent/helm/spec.md)).
//! Values are as sensitive as Secrets: no `Debug`, and plain copies are zeroized.

use std::collections::BTreeMap;
use std::io::Read;
use std::ops::Range;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use flate2::read::GzDecoder;
use serde::Deserialize;
use serde_json::{Map, Value};
use zeroize::{Zeroize, Zeroizing};

use crate::browse::Health;
use crate::model::SecretObj;
use crate::value::SecretValue;
use crate::yaml_syntax::{YamlToken, yaml_tokens};

const SECRET_TYPE: &str = "helm.sh/release.v1";
const NAME_PREFIX: &str = "sh.helm.release.v1.";
/// Secrets are at most 1 MiB, so more than this unpacked isn't a real release.
const MAX_UNPACKED: usize = 64 * 1024 * 1024;

/// HE2: a release's latest revision, before it's decoded.
#[derive(Clone)]
pub struct ReleaseRef {
    pub name: String,
    pub revision: u32,
    pub secret: Arc<SecretObj>,
}

/// The release name and revision in a Helm Secret's name.
fn parse_name(s: &SecretObj) -> Option<(&str, u32)> {
    if s.type_ != SECRET_TYPE {
        return None;
    }
    let (name, revision) = s.name.strip_prefix(NAME_PREFIX)?.rsplit_once(".v")?;
    Some((name, revision.parse().ok()?))
}

/// HE2: each release's latest revision, by namespace and name.
pub fn releases(secrets: &[Arc<SecretObj>]) -> Vec<ReleaseRef> {
    let mut latest: BTreeMap<(&str, &str), (u32, &Arc<SecretObj>)> = BTreeMap::new();
    for s in secrets {
        let Some((name, revision)) = parse_name(s) else {
            continue;
        };
        let e = latest
            .entry((s.namespace.as_str(), name))
            .or_insert((revision, s));
        if revision > e.0 {
            *e = (revision, s);
        }
    }
    latest
        .into_iter()
        .map(|((_, name), (revision, secret))| ReleaseRef {
            name: name.to_string(),
            revision,
            secret: secret.clone(),
        })
        .collect()
}

pub struct Release {
    pub status: String,
    pub updated: Option<i64>,
    pub description: String,
    pub chart: Chart,
    /// HE6: `helm get values`. `None` when empty.
    pub user_values: Option<Values>,
    /// HE6: `helm get values --all`.
    pub all_values: Option<Values>,
}

/// A block of values as YAML, with its syntax colours.
pub struct Values {
    pub yaml: Arc<SecretValue>,
    pub tokens: Vec<(Range<usize>, YamlToken)>,
}

/// HE5: from `Chart.yaml`.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Chart {
    pub name: String,
    pub version: String,
    pub app_version: String,
    pub description: String,
    #[serde(rename = "type")]
    pub type_: String,
    pub home: String,
    pub deprecated: bool,
    #[serde(deserialize_with = "null_as_default")]
    pub dependencies: Vec<Dependency>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Dependency {
    pub name: String,
    pub version: String,
    pub repository: String,
}

/// The parts of the stored release that are read. serde skips the rest.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Stored {
    info: Info,
    chart: StoredChart,
    #[serde(deserialize_with = "null_as_default")]
    config: Map<String, Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Info {
    status: String,
    last_deployed: String,
    description: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct StoredChart {
    #[serde(deserialize_with = "null_as_default")]
    metadata: Chart,
    #[serde(deserialize_with = "null_as_default")]
    values: Map<String, Value>,
}

/// Go writes an empty map or list as `null`.
fn null_as_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// Decodes a release Secret. Errors never quote its content.
pub fn decode(secret: &SecretObj) -> Result<Release, String> {
    let value = secret
        .data
        .iter()
        .find(|(k, _)| k == "release")
        .map(|(_, v)| v)
        .ok_or("The Secret has no release data.")?;
    let json = unpack(value.expose())?;
    let stored: Stored =
        serde_json::from_slice(&json).map_err(|_| "The release data isn't valid.")?;
    drop(json);
    let Stored {
        info,
        chart,
        config,
    } = stored;
    let user_values = to_values(&config);
    let mut all = chart.values;
    merge(&mut all, config);
    let all_values = to_values(&all);
    wipe(Value::Object(all));
    Ok(Release {
        status: info.status,
        // Go's zero time means "never".
        updated: info
            .last_deployed
            .parse::<jiff::Timestamp>()
            .ok()
            .map(|t| t.as_second())
            .filter(|s| *s > 0),
        description: info.description,
        chart: chart.metadata,
        user_values,
        all_values,
    })
}

/// Base64, then gzip (very old releases aren't zipped).
fn unpack(data: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
    let raw = Zeroizing::new(
        STANDARD
            .decode(data)
            .map_err(|_| "The release data isn't base64.")?,
    );
    if !raw.starts_with(&[0x1f, 0x8b, 0x08]) {
        return Ok(raw);
    }
    // The last 4 bytes give the unpacked size. Reserving it up front means the buffer
    // never moves and leaves no plain copy behind.
    let size = raw
        .last_chunk::<4>()
        .map_or(0, |b| u32::from_le_bytes(*b) as usize);
    if size > MAX_UNPACKED {
        return Err("The release is too large to show.".into());
    }
    let mut out = Zeroizing::new(Vec::with_capacity(size + 64));
    GzDecoder::new(raw.as_slice())
        .take(MAX_UNPACKED as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| "The release data can't be unzipped.")?;
    if out.len() > MAX_UNPACKED {
        return Err("The release is too large to show.".into());
    }
    Ok(out)
}

/// Helm's rule: maps merge, anything else is replaced, and a `null` removes the default.
fn merge(base: &mut Map<String, Value>, over: Map<String, Value>) {
    for (k, v) in over {
        match (base.get_mut(&k), v) {
            (_, Value::Null) => {
                if let Some(old) = base.remove(&k) {
                    wipe(old);
                }
            }
            (Some(Value::Object(b)), Value::Object(o)) => merge(b, o),
            (_, v) => {
                if let Some(old) = base.insert(k, v) {
                    wipe(old);
                }
            }
        }
    }
}

fn to_values(map: &Map<String, Value>) -> Option<Values> {
    if map.is_empty() {
        return None;
    }
    let yaml = serde_saphyr::to_string(map).unwrap_or_else(|_| "# could not render YAML\n".into());
    let tokens = yaml_tokens(&yaml);
    Some(Values {
        yaml: Arc::new(SecretValue::new(yaml.into_bytes())),
        tokens,
    })
}

fn wipe(v: Value) {
    match v {
        Value::String(mut s) => s.zeroize(),
        Value::Array(a) => a.into_iter().for_each(wipe),
        Value::Object(o) => o.into_iter().for_each(|(_, v)| wipe(v)),
        _ => {}
    }
}

/// HE2.
pub fn health(status: &str) -> Health {
    match status {
        "deployed" => Health::Good,
        "failed" => Health::Bad,
        "uninstalling" => Health::Warn,
        s if s.starts_with("pending") => Health::Warn,
        _ => Health::Neutral,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use serde_json::json;
    use std::io::Write;

    fn secret(ns: &str, name: &str, type_: &str, release: &[u8]) -> Arc<SecretObj> {
        Arc::new(SecretObj {
            namespace: ns.into(),
            name: name.into(),
            type_: type_.into(),
            created: None,
            resource_version: None,
            data: vec![(
                "release".into(),
                Arc::new(SecretValue::new(release.to_vec())),
            )],
        })
    }

    fn pack(v: &Value) -> Vec<u8> {
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(v.to_string().as_bytes()).unwrap();
        STANDARD.encode(gz.finish().unwrap()).into_bytes()
    }

    fn decoded(v: &Value) -> Release {
        decode(&secret("a", "x", SECRET_TYPE, &pack(v)))
            .ok()
            .unwrap()
    }

    fn text(v: &Option<Values>) -> Value {
        let yaml = v.as_ref().unwrap().yaml.revealed_text();
        serde_saphyr::from_str(&yaml).unwrap()
    }

    #[test]
    fn keeps_each_latest_revision() {
        let s = |ns, name| secret(ns, name, SECRET_TYPE, b"");
        let got: Vec<_> = releases(&[
            s("a", "sh.helm.release.v1.web.v9"),
            s("a", "sh.helm.release.v1.web.v10"),
            s("b", "sh.helm.release.v1.web.v2"),
            s("a", "sh.helm.release.v1.my.v2.app.v1"),
            s("a", "sh.helm.release.v1.broken"),
            secret("a", "sh.helm.release.v1.fake.v1", "Opaque", b""),
        ])
        .into_iter()
        .map(|r| (r.secret.namespace.clone(), r.name, r.revision))
        .collect();
        let want = [("a", "my.v2.app", 1), ("a", "web", 10), ("b", "web", 2)];
        assert_eq!(got, want.map(|(n, r, v)| (n.into(), r.into(), v)));
    }

    #[test]
    fn reads_chart_and_values() {
        let r = decoded(&json!({
            "name": "web",
            "info": {"status": "deployed", "description": "Upgrade complete", "notes": "x",
                "last_deployed": "2026-12-29T10:00:00.123456789+07:00"},
            "chart": {
                "metadata": {"name": "nginx", "version": "1.2.3", "appVersion": "1.27",
                    "type": "application",
                    "dependencies": [{"name": "common", "version": "2.x", "repository": "oci://r"}]},
                "templates": [{"name": "t", "data": "aGk="}],
                "values": {"replicas": 1, "image": {"tag": "1", "repo": "nginx"}, "debug": true}
            },
            "config": {"image": {"tag": "2"}, "debug": null, "password": "hunter2"},
            "manifest": "kind: Secret"
        }));
        assert_eq!(r.status, "deployed");
        assert_eq!(r.updated, Some(1_798_513_200));
        assert_eq!((&*r.chart.name, &*r.chart.app_version), ("nginx", "1.27"));
        assert_eq!(r.chart.dependencies[0].repository, "oci://r");
        assert_eq!(
            text(&r.user_values),
            json!({"image": {"tag": "2"}, "debug": null, "password": "hunter2"})
        );
        assert_eq!(
            text(&r.all_values),
            json!({"replicas": 1, "image": {"tag": "2", "repo": "nginx"}, "password": "hunter2"})
        );
    }

    #[test]
    fn empty_and_missing_parts() {
        let r = decoded(&json!({
            "info": {"status": "failed", "last_deployed": "0001-01-01T00:00:00Z"},
            "chart": {"metadata": {"name": "c", "dependencies": null}, "values": null},
            "config": null
        }));
        assert!(r.user_values.is_none() && r.all_values.is_none());
        assert_eq!(r.updated, None);
        assert!(r.chart.dependencies.is_empty());
    }

    #[test]
    fn errors_never_quote_the_data() {
        let zipped = pack(&json!({"config": "hunter2"}));
        let cut = STANDARD.encode(&STANDARD.decode(&zipped).unwrap()[..20]);
        let plain = STANDARD.encode("hunter2");
        for data in [
            b"!hunter2!".as_slice(),
            &zipped,
            cut.as_bytes(),
            plain.as_bytes(),
        ] {
            let e = decode(&secret("a", "x", SECRET_TYPE, data)).err().unwrap();
            assert!(!e.contains("hunter2"), "{e}");
        }
    }
}
